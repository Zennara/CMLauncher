using System.Text.Json;
using System.Security.Cryptography;
using SteamKit2;

namespace CMLauncher.SteamHelper;

internal static class SelfTest
{
    public static async Task<int> Run()
    {
        var root = Path.GetFullPath(Path.Combine(Path.GetTempPath(), "cm-launcher-validation"));
        var failures = new List<string>();
        foreach (var name in new[] { "../escape", "a/../../escape", "/absolute", "C:\\escape", "a:stream", "CON.txt", "nested\\..\\escape", ".cm-launcher-download.json", "AUX", "a//b", "a./b", "a/../b", "CONOUT$", "COM\u00b9.txt" })
        {
            try { SafePaths.Resolve(root, name); failures.Add($"Accepted unsafe path: {name}"); }
            catch (UserError) { }
        }
        if (SafePaths.Resolve(root, "Content\\Textures\\tile.xnb") != Path.Combine(root, "Content", "Textures", "tile.xnb"))
            failures.Add("Windows manifest separators were not normalized.");
        foreach (var (app, depot, valid) in new[] { (253430, 253431, true), (675210, 675211, true), (253430, 675211, false), (1, 2, false) })
        {
            using var request = JsonDocument.Parse(JsonSerializer.Serialize(new { app_id = app, depot_id = depot, manifest_id = "1234", destination = root }));
            try { DownloadSpec.Parse(request.RootElement); if (!valid) failures.Add("Accepted unsupported app/depot pair."); }
            catch (UserError) { if (valid) failures.Add("Rejected supported app/depot pair."); }
        }
        await CheckProtocol(failures);
        CheckManifests(root, failures);
        CheckSessionState(failures);
        var authChecks = CheckPersistentAuth(failures);
        foreach (var failure in failures) Console.Error.WriteLine(failure);
        Console.WriteLine(JsonSerializer.Serialize(new { type = "self_test", passed = failures.Count == 0, checks = 38 + authChecks }));
        return failures.Count == 0 ? 0 : 1;
    }

    private static int CheckPersistentAuth(List<string> failures)
    {
        var checks = 0;
        void Check(bool condition, string failure) { checks++; if (!condition) failures.Add(failure); }
        foreach (var invalid in new[] { "", "contains space", "contains\nnewline", new string('x', 16385) })
        {
            try { AuthValidation.ValidateRefresh("account", invalid); Check(false, "Accepted invalid saved token."); }
            catch (UserError) { Check(true, ""); }
        }
        try { AuthValidation.ValidateRefresh("account", "header.payload.signature"); Check(true, ""); }
        catch (UserError) { Check(false, "Rejected well-formed nonempty token."); }
        foreach (var status in new[] { EResult.InvalidPassword, EResult.Expired, EResult.Revoked, EResult.InvalidSignature, EResult.CachedCredentialInvalid })
            Check(AuthValidation.IsExpired(status), "Explicit token rejection was not classified as expired.");
        foreach (var status in new[] { EResult.NoConnection, EResult.Timeout, EResult.AccessDenied, EResult.ServiceUnavailable })
            Check(!AuthValidation.IsExpired(status), "Transient/restricted account result was classified as token expiration.");
        var profile = new UserProfile();
        var avatar = Enumerable.Range(1, 20).Select(i => (byte)i).ToArray();
        Check(!profile.Update(123, 456, "other account", avatar) && profile.Snapshot.SteamId == "", "Another user's persona changed this profile.");
        profile.Update(123, 123, "Player\nName", avatar);
        Check(profile.Snapshot == new ProfileSnapshot("123", "PlayerName", Convert.ToHexString(avatar).ToLowerInvariant()), "Own profile/name/hash normalization failed.");
        profile.Update(123, 123, null, null);
        Check(profile.Snapshot.PersonaName == "PlayerName" && profile.Snapshot.AvatarHash.Length == 40, "Partial persona callback erased cached profile.");
        profile.Update(123, 123, null, new byte[20]);
        Check(profile.Snapshot.AvatarHash == "", "Removed avatar retained old image hash.");
        Check(UserProfile.NormalizeAvatar(new byte[21]) == "", "Malformed avatar hash accepted.");
        var events = 0;
        using var state = new SessionState(_ => { });
        state.SignedIn();
        state.AnnounceProfile(() => events++);
        Check(events == 0, "Profile was announced before login completion.");
        state.AnnounceLogin(() => { });
        state.AnnounceProfile(() => events++);
        Check(events == 1, "Authenticated profile update was suppressed.");
        state.Lost("test disconnect");
        state.AnnounceProfile(() => events++);
        Check(events == 1, "Disconnected profile update was announced.");
        return checks;
    }

    private static void CheckSessionState(List<string> failures)
    {
        var events = new List<string>();
        using var state = new SessionState(events.Add);
        state.SignedIn();
        if (!state.Authenticated) failures.Add("Session did not become authenticated.");
        state.AnnounceLogin(() => { });
        state.Lost("connection lost");
        state.Lost("logged off");
        if (state.Authenticated || !state.Disconnected.IsCancellationRequested || events.Count != 1)
            failures.Add("Session loss did not clear state/cancel pending work/emit exactly once.");
        using var intentional = new SessionState(events.Add);
        intentional.SignedIn();
        intentional.AnnounceLogin(() => { });
        intentional.Stop();
        intentional.Lost("intentional disconnect");
        if (events.Count != 1) failures.Add("Intentional shutdown emitted session loss.");
        using var prelogin = new SessionState(events.Add);
        prelogin.Lost("pre-login disconnect");
        if (!prelogin.Disconnected.IsCancellationRequested || events.Count != 1)
            failures.Add("Pre-login disconnect did not cancel waiting login without a session event.");
        prelogin.SignedIn();
        try { prelogin.AnnounceLogin(() => failures.Add("Disconnected session announced a successful login.")); failures.Add("Disconnected session accepted login completion."); }
        catch (UserError) { }
    }

    private static void CheckManifests(string root, List<string> failures)
    {
        static DepotManifest.FileData File(string name, ulong size = 0, string target = "") =>
            new(name, [], (EDepotFileFlag)0, size, SHA1.HashData([]), target, false, 0);
        try { Downloader.ValidateFiles(new[] { File("Content/empty.txt") }, root); }
        catch (UserError) { failures.Add("Valid empty file rejected."); }
        var gap = File("gap", 1);
        gap.Chunks.Add(new(new byte[20], 0, 1, 16, 1));
        foreach (var (description, files) in new[]
        {
            ("case collision", new[] { File("A.txt"), File("a.txt") }),
            ("file-directory conflict", new[] { File("folder"), File("folder/a.txt") }),
            ("symbolic link", new[] { File("link", target: "outside") }),
            ("chunk gap", new[] { gap }),
            ("missing chunks", new[] { File("missing", 1) }),
            ("empty manifest", Array.Empty<DepotManifest.FileData>())
        })
        {
            try { Downloader.ValidateFiles(files, root); failures.Add($"Accepted manifest with {description}."); }
            catch (UserError) { }
        }
    }

    private static async Task CheckProtocol(List<string> failures)
    {
        var originalIn = Console.In;
        var originalOut = Console.Out;
        using var captured = new StringWriter();
        try
        {
            Console.SetOut(captured);
            await using var host = new Host();
            Console.SetIn(new StringReader("{\"id\":\"hello-1\",\"command\":\"hello\"}\n{\"id\":\"download-1\",\"command\":\"download\"}\n{\"id\":\"login-1\",\"command\":\"login\",\"username\":\"\",\"password\":\"DO_NOT_ECHO\"}\n"));
            await host.Run();
            var lines = captured.ToString().Split('\n', StringSplitOptions.RemoveEmptyEntries).Select(line => JsonDocument.Parse(line)).ToArray();
            try
            {
                if (lines.Length != 3 || lines[0].RootElement.GetProperty("type").GetString() != "hello" || lines[0].RootElement.GetProperty("protocol").GetInt32() != 2)
                    failures.Add("Hello or pre-login error protocol failed.");
                if (lines[1].RootElement.GetProperty("type").GetString() != "error" || lines[2].RootElement.GetProperty("type").GetString() != "error")
                    failures.Add("Invalid login/download was not rejected.");
                if (captured.ToString().Contains("DO_NOT_ECHO")) failures.Add("Protocol echoed a password.");
            }
            finally { foreach (var line in lines) line.Dispose(); }
            captured.GetStringBuilder().Clear();
            Console.SetIn(new StringReader(JsonSerializer.Serialize(new { id = "refresh-invalid", command = "login_refresh", username = "account", refresh_token = "DO_NOT_ECHO invalid" }) + "\n"));
            await host.Run();
            using (var rejected = JsonDocument.Parse(captured.ToString()))
            {
                if (rejected.RootElement.GetProperty("type").GetString() != "error" || captured.ToString().Contains("DO_NOT_ECHO"))
                    failures.Add("Malformed refresh login was not rejected without disclosing the token.");
            }
            captured.GetStringBuilder().Clear();
            using var cancellation = new CancellationTokenSource();
            var pending = host.Ask("challenge-test", "totp", "Test challenge", cancellation.Token);
            using var challenge = JsonDocument.Parse(captured.ToString());
            var challengeId = challenge.RootElement.GetProperty("challenge_id").GetString();
            captured.GetStringBuilder().Clear();
            Console.SetIn(new StringReader(JsonSerializer.Serialize(new { id = "answer", command = "auth_response", challenge_id = challengeId, value = 123 }) + "\n"));
            await host.Run();
            if (pending.IsCompleted) failures.Add("Malformed auth response consumed the active challenge.");
            Console.SetIn(new StringReader(JsonSerializer.Serialize(new { id = "answer", command = "auth_response", challenge_id = challengeId, value = "12345" }) + "\n"));
            await host.Run();
            if (await pending.WaitAsync(TimeSpan.FromSeconds(1)) != "12345") failures.Add("Steam Guard response routing failed.");
            pending = host.Ask("cancel-test", "email", "Test cancellation", cancellation.Token);
            cancellation.Cancel();
            try { await pending; failures.Add("Canceled Steam Guard prompt did not unblock."); }
            catch (OperationCanceledException) { }
        }
        finally { Console.SetIn(originalIn); Console.SetOut(originalOut); }
    }
}
