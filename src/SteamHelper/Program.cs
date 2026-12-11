using System.Collections.Concurrent;
using System.Text.Json;
using SteamKit2;
using SteamKit2.Authentication;

namespace CMLauncher.SteamHelper;

internal static class Program
{
    public static async Task<int> Main(string[] args)
    {
        if (args.SequenceEqual(new[] { "--self-test" })) return await SelfTest.Run();
        if (args.Length != 0)
        {
            Console.Error.WriteLine("Use the JSONL protocol on stdin; credentials are never command-line arguments.");
            return 2;
        }
        await using var host = new Host();
        await host.Run();
        return 0;
    }
}

internal class UserError(string message) : Exception(message);
internal sealed class AuthExpiredError() : UserError("Saved Steam sign-in expired. Sign in again.");
internal sealed class DepotAccessDeniedError() : UserError("Steam denied this account access to the game's depot.");

internal static class Wire
{
    private static readonly object Gate = new();
    public static void Send(object value)
    {
        lock (Gate)
        {
            Console.Out.WriteLine(JsonSerializer.Serialize(value));
            Console.Out.Flush();
        }
    }
    public static string Text(JsonElement request, string name, int limit = 4096)
    {
        if (!request.TryGetProperty(name, out var value) || value.ValueKind != JsonValueKind.String)
            throw new UserError($"Missing string field: {name}.");
        var result = value.GetString()!;
        if (result.Length > limit) throw new UserError($"Field too long: {name}.");
        return result;
    }
    public static string OptionalText(JsonElement request, string name, string fallback) =>
        request.TryGetProperty(name, out _) ? Text(request, name) : fallback;
    public static uint Number(JsonElement request, string name)
    {
        if (!request.TryGetProperty(name, out var value) || !value.TryGetUInt32(out var result))
            throw new UserError($"Invalid number field: {name}.");
        return result;
    }
}

internal sealed class Host : IAsyncDisposable
{
    private readonly ConcurrentDictionary<string, TaskCompletionSource<string>> challenges = new();
    private CancellationTokenSource? operationCancellation;
    private Task? operation;
    private SteamSession? steam;

    public async Task Run()
    {
        while (await Console.In.ReadLineAsync() is { } line)
        {
            var id = "";
            try
            {
                if (line.Length > 65536) throw new UserError("Request exceeds 64 KiB.");
                using var document = JsonDocument.Parse(line);
                var request = document.RootElement;
                id = Wire.Text(request, "id", 128);
                var command = Wire.Text(request, "command", 32);
                switch (command)
                {
                    case "hello":
                        Wire.Send(new { id, type = "hello", protocol = 2, version = "1.2.2", operations = new[] { "login", "login_qr", "login_refresh", "download", "auth_response", "cancel", "quit" } });
                        break;
                    case "auth_response":
                        var challenge = Wire.Text(request, "challenge_id", 128);
                        var answer = Wire.Text(request, "value", 128);
                        if (!challenges.TryRemove(challenge, out var response))
                            throw new UserError("That Steam Guard challenge is no longer active.");
                        response.TrySetResult(answer);
                        break;
                    case "cancel":
                        operationCancellation?.Cancel();
                        Wire.Send(new { id, type = "status", message = "Cancellation requested." });
                        break;
                    case "quit":
                        return;
                    case "login":
                    case "login_qr":
                    case "login_refresh":
                    case "download":
                        if (operation is { IsCompleted: false }) throw new UserError("Another Steam operation is active.");
                        operationCancellation?.Dispose();
                        operationCancellation = new CancellationTokenSource();
                        var copy = request.Clone();
                        operation = Execute(id, command, copy, operationCancellation.Token);
                        break;
                    default:
                        throw new UserError("Unknown command.");
                }
            }
            catch (UserError error) { Wire.Send(new { id, type = "error", message = error.Message }); }
            catch (JsonException) { Wire.Send(new { id, type = "error", message = "Invalid JSON request." }); }
            catch (Exception) { Wire.Send(new { id, type = "error", message = "Invalid request." }); }
        }
    }

    private async Task Execute(string id, string command, JsonElement request, CancellationToken token)
    {
        var completed = false;
        var signingIn = command is "login" or "login_qr" or "login_refresh";
        try
        {
            if (signingIn)
            {
                var qr = command == "login_qr";
                var username = qr ? "" : Wire.Text(request, "username", 256);
                var restoring = command == "login_refresh";
                var password = qr || restoring ? "" : Wire.Text(request, "password", 1024);
                var refreshToken = restoring ? Wire.Text(request, "refresh_token", 16384) : "";
                if (restoring) AuthValidation.ValidateRefresh(username, refreshToken);
                else if (!qr && (string.IsNullOrWhiteSpace(username) || password.Length == 0))
                    throw new UserError("Enter a Steam account name and password.");
                if (qr)
                {
                    await LoginWithQr(id, token);
                }
                else
                {
                    var next = await ConnectSession(id);
                    if (restoring) await next.LoginRefresh(username, refreshToken, token);
                    else await next.Login(username, password, new Authenticator(this, id, token), token);
                }
                var loggedIn = steam!;
                loggedIn.AnnounceLogin(() =>
                {
                    var profile = loggedIn.Profile;
                    // Refresh tokens are secret protocol payloads, never diagnostics.
                    Wire.Send(new { id, type = "complete", operation = "login", username = loggedIn.AccountName,
                        refresh_token = loggedIn.RefreshToken, steam_id = profile.SteamId,
                        persona_name = profile.PersonaName, avatar_hash = profile.AvatarHash });
                });
            }
            else
            {
                if (steam is not { LoggedOn: true }) throw new UserError("Sign in to Steam before downloading.");
                var spec = DownloadSpec.Parse(request);
                await Downloader.Download(steam, spec, (done, total, message) =>
                    Wire.Send(new { id, type = "progress", completed = done, total, message }), token);
                Wire.Send(new { id, type = "complete", operation = "download" });
            }
            completed = true;
        }
        catch (OperationCanceledException) { Wire.Send(new { id, type = "error", message = "Operation canceled." }); }
        catch (AuthExpiredError error) { Wire.Send(new { id, type = "error", code = "auth_expired", message = error.Message }); }
        catch (DepotAccessDeniedError error) { Wire.Send(new { id, type = "error", code = "depot_access_denied", message = error.Message }); }
        catch (UserError error) { Wire.Send(new { id, type = "error", message = error.Message }); }
        catch (Exception error)
        {
            // Third-party exception messages can contain URLs or tokens.
            Wire.Send(new { id, type = "error", message = $"Steam operation failed ({error.GetType().Name}). Check your connection and try again." });
        }
        finally
        {
            foreach (var challenge in challenges)
                if (challenges.TryRemove(challenge.Key, out var pending)) pending.TrySetCanceled();
            if (signingIn && !completed && steam != null)
            {
                await steam.DisposeAsync();
                steam = null;
            }
        }
    }

    private async Task<SteamSession> ConnectSession(string id)
    {
        if (steam != null) await steam.DisposeAsync();
        steam = null;
        steam = new SteamSession(message =>
        {
            operationCancellation?.Cancel();
            Wire.Send(new { id = "", type = "session", authenticated = false, message });
        }, profile => Wire.Send(new { id = "", type = "profile", steam_id = profile.SteamId,
            persona_name = profile.PersonaName, avatar_hash = profile.AvatarHash }));
        Wire.Send(new { id, type = "status", message = "Connecting to Steam." });
        return steam;
    }

    private async Task LoginWithQr(string id, CancellationToken cancellation)
    {
        var sessionLength = TimeSpan.FromMinutes(5);
        using var timeout = CancellationTokenSource.CreateLinkedTokenSource(cancellation);
        timeout.CancelAfter(sessionLength);
        Wire.Send(new { id, type = "status", code = "qr_started", qr_session_ms = (long)sessionLength.TotalMilliseconds,
            message = "Requesting a Steam sign-in code." });
        var token = timeout.Token;
        try
        {
            while (true)
            {
                token.ThrowIfCancellationRequested();
                var next = await ConnectSession(id);
                try
                {
                    await next.LoginQr(url => Wire.Send(new { id, type = "qr_challenge", qr_url = url }), token);
                    return;
                }
                catch (QrChallengeExpiredError)
                {
                    token.ThrowIfCancellationRequested();
                    Wire.Send(new { id, type = "status", code = "qr_renewing", message = "Requesting a new Steam sign-in code." });
                    await Task.Delay(TimeSpan.FromSeconds(1), token);
                }
            }
        }
        catch (OperationCanceledException) when (!cancellation.IsCancellationRequested && token.IsCancellationRequested)
        {
            throw new UserError("Steam QR sign-in timed out. Request a new code.");
        }
    }

    internal async Task<string> Ask(string id, string method, string message, CancellationToken token)
    {
        var challengeId = Guid.NewGuid().ToString("N");
        var completion = new TaskCompletionSource<string>(TaskCreationOptions.RunContinuationsAsynchronously);
        challenges[challengeId] = completion;
        Wire.Send(new { id, type = "challenge", challenge_id = challengeId, method, message });
        try { return await completion.Task.WaitAsync(token); }
        finally { challenges.TryRemove(challengeId, out _); }
    }

    private sealed class Authenticator(Host host, string id, CancellationToken token) : IAuthenticator
    {
        public Task<string> GetDeviceCodeAsync(bool previousCodeWasIncorrect) => host.Ask(id, "totp",
            previousCodeWasIncorrect ? "That code was rejected. Enter the current Steam Guard code." : "Enter your Steam Guard code.", token);
        public Task<string> GetEmailCodeAsync(string email, bool previousCodeWasIncorrect) => host.Ask(id, "email",
            previousCodeWasIncorrect ? "That code was rejected. Enter the new code from Steam's email." : "Enter the Steam Guard code sent to your email.", token);
        public Task<bool> AcceptDeviceConfirmationAsync()
        {
            Wire.Send(new { id, type = "challenge", challenge_id = "approval", method = "approval", message = "Approve this sign-in in your Steam mobile app." });
            return Task.FromResult(true);
        }
    }

    public async ValueTask DisposeAsync()
    {
        operationCancellation?.Cancel();
        if (operation != null) await operation;
        if (steam != null) await steam.DisposeAsync();
        operationCancellation?.Dispose();
    }
}
