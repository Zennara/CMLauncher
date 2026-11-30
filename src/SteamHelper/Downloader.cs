using System.Net;
using System.Security.Cryptography;
using System.Text.Json;
using SteamKit2;
using SteamKit2.CDN;

namespace CMLauncher.SteamHelper;

internal static class Downloader
{
    public static async Task Download(SteamSession steam, DownloadSpec spec, Action<ulong, ulong, string> progress, CancellationToken token)
    {
        progress(0, 0, "Requesting access to the Steam depot.");
        // Steam grants the depot key and manifest request code only for authorized content.
        var key = await steam.Apps.GetDepotDecryptionKey(spec.DepotId, spec.AppId).ToTask().WaitAsync(TimeSpan.FromSeconds(30), token);
        if (key.Result == EResult.AccessDenied) throw new DepotAccessDeniedError();
        if (key.Result != EResult.OK) throw new UserError($"Steam could not supply the depot key: {key.Result}.");
        var code = await steam.Content.GetManifestRequestCode(spec.DepotId, spec.AppId, spec.ManifestId, spec.Branch).WaitAsync(TimeSpan.FromSeconds(30), token);
        if (code == 0) throw new UserError("Steam did not authorize this historical manifest. Check ownership and branch access.");
        var available = await steam.Content.GetServersForSteamPipe().WaitAsync(TimeSpan.FromSeconds(30), token);
        var servers = available.Where(s => !string.IsNullOrWhiteSpace(s.Host) && !s.UseAsProxy && (s.Type == "CDN" || s.Type == "SteamCache") &&
            (s.AllowedAppIds.Length == 0 || s.AllowedAppIds.Contains(spec.AppId))).OrderBy(s => s.WeightedLoad).Take(12).ToArray();
        if (servers.Length == 0) throw new UserError("Steam returned no usable content servers.");
        using var cdn = new Client(steam.Client);
        var tokens = new Dictionary<string, string>();
        var nextServer = 0;
        async Task<T> Fetch<T>(string phase, Func<Server, string?, Task<T>> action)
        {
            var refreshedHosts = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
            for (var attempt = 0; ; attempt++)
            {
                token.ThrowIfCancellationRequested();
                var server = servers[nextServer++ % servers.Length];
                tokens.TryGetValue(server.Host!, out var auth);
                try { return await action(server, auth).WaitAsync(token); }
                catch (SteamKitWebRequestException error) when (error.StatusCode is HttpStatusCode.Forbidden or HttpStatusCode.Unauthorized && attempt < 5)
                {
                    if (ShouldRefreshCdnAuth(error.StatusCode, !refreshedHosts.Add(server.Host!)))
                    {
                        var result = await steam.Content.GetCDNAuthToken(spec.AppId, spec.DepotId, server.Host!).WaitAsync(TimeSpan.FromSeconds(30), token);
                        if (result.Result != EResult.OK) throw new UserError($"Steam content authorization failed: {result.Result}.");
                        tokens[server.Host!] = result.Token;
                        nextServer--;
                    }
                    else
                    {
                        // This host rejected a freshly obtained token. Rotate
                        // instead of exhausting every attempt on the same host.
                        await Task.Delay(TimeSpan.FromMilliseconds(250 * (attempt + 1)), token);
                    }
                }
                catch (Exception error) when (attempt < 5 && !token.IsCancellationRequested &&
                    error is HttpRequestException or SteamKitWebRequestException or IOException or TaskCanceledException)
                {
                    await Task.Delay(TimeSpan.FromMilliseconds(250 * (attempt + 1)), token);
                }
                catch (SteamKitWebRequestException error)
                {
                    // Do not include exception text, URLs, headers or tokens.
                    throw CdnFailure(phase, error.StatusCode);
                }
            }
        }

        progress(0, 0, "Downloading the Steam manifest.");
        var manifest = await Fetch("manifest", (server, auth) => cdn.DownloadManifestAsync(spec.DepotId, spec.ManifestId, code, server, key.DepotKey, cdnAuthToken: auth));
        if (manifest.DepotID != spec.DepotId || manifest.ManifestGID != spec.ManifestId || manifest.FilenamesEncrypted)
            throw new UserError("Steam returned an unexpected or unreadable manifest.");
        var files = ValidateManifest(manifest, spec.Destination);
        PrepareStage(spec);
        await WriteMarker(spec, false, token);
        var parts = Path.Combine(spec.Destination, SafePaths.Parts);
        SafePaths.RejectLinks(parts);
        Directory.CreateDirectory(parts);
        ulong total = 0;
        foreach (var file in files) total = checked(total + file.File.TotalSize);
        ulong completed = 0;

        foreach (var item in files)
        {
            token.ThrowIfCancellationRequested();
            SafePaths.RejectLinks(item.Path);
            Directory.CreateDirectory(Path.GetDirectoryName(item.Path)!);
            if (await IsVerified(item.Path, item.File, token))
            {
                completed += item.File.TotalSize;
                progress(completed, total, "Verified cached file.");
                continue;
            }
            if (await TryReuseFile(item.File, item.Path, parts, spec.ReuseSources, token))
            {
                completed += item.File.TotalSize;
                progress(completed, total, "Verified and copied an existing local file.");
                continue;
            }
            var temporary = Path.Combine(parts, Guid.NewGuid().ToString("N"));
            try
            {
                await using (var output = new FileStream(temporary, FileMode.CreateNew, FileAccess.Write, FileShare.None, 65536, true))
                {
                    foreach (var chunk in item.File.Chunks.OrderBy(c => c.Offset))
                    {
                        var bytes = new byte[checked((int)chunk.UncompressedLength)];
                        var length = await Fetch("chunk", async (server, auth) =>
                        {
                            var received = await cdn.DownloadDepotChunkAsync(spec.DepotId, chunk, server, bytes, key.DepotKey, cdnAuthToken: auth);
                            // SteamKit also decrypts, decompresses and verifies the Adler32 checksum.
                            if (received != bytes.Length || !CryptographicOperations.FixedTimeEquals(SHA1.HashData(bytes), chunk.ChunkID!))
                                throw new InvalidDataException("Steam chunk verification failed.");
                            return received;
                        });
                        if (length != bytes.Length) throw new UserError("A downloaded Steam chunk has an unexpected length.");
                        await output.WriteAsync(bytes, token);
                        completed += (uint)length;
                        progress(completed, total, "Downloading and verifying game files.");
                    }
                    await output.FlushAsync(token);
                }
                if (!await IsVerified(temporary, item.File, token)) throw new UserError("A downloaded Steam file failed SHA-1 verification.");
                token.ThrowIfCancellationRequested();
                SafePaths.RejectLinks(item.Path);
                File.Move(temporary, item.Path, overwrite: true);
            }
            finally
            {
                // This exact file was created by this operation under its owned staging marker.
                if (File.Exists(temporary)) File.Delete(temporary);
            }
        }
        foreach (var directory in manifest.Files!.Where(f => f.Flags.HasFlag(EDepotFileFlag.Directory)))
        {
            var path = SafePaths.Resolve(spec.Destination, directory.FileName.TrimEnd('/', '\\'));
            SafePaths.RejectLinks(path);
            Directory.CreateDirectory(path);
        }
        if (Directory.EnumerateFileSystemEntries(parts).Any())
            throw new UserError("This staging directory contains files from an interrupted attempt. Start a new download stage.");
        ValidateStageContents(spec.Destination, manifest.Files!);
        await WriteMarker(spec, true, token);
        progress(total, total, "Download verified.");
    }

    internal static bool ShouldRefreshCdnAuth(HttpStatusCode status, bool alreadyRefreshed) =>
        !alreadyRefreshed && status is HttpStatusCode.Unauthorized or HttpStatusCode.Forbidden;

    internal static UserError CdnFailure(string phase, HttpStatusCode status) =>
        new($"Steam CDN {(phase == "manifest" ? "manifest" : "chunk")} request failed (HTTP {(int)status}).");

    private static void ValidateStageContents(string root, IEnumerable<DepotManifest.FileData> files)
    {
        var comparer = OperatingSystem.IsWindows() ? StringComparer.OrdinalIgnoreCase : StringComparer.Ordinal;
        var allowed = new HashSet<string>(comparer) { Path.Combine(root, SafePaths.Marker), Path.Combine(root, SafePaths.Parts) };
        foreach (var file in files)
        {
            var path = SafePaths.Resolve(root, file.FileName.TrimEnd('/', '\\'));
            allowed.Add(path);
            for (var parent = Path.GetDirectoryName(path); parent != null && !comparer.Equals(parent, root); parent = Path.GetDirectoryName(parent))
                allowed.Add(parent);
        }
        var directories = new Stack<string>();
        directories.Push(root);
        while (directories.TryPop(out var directory))
        {
            foreach (var entry in Directory.EnumerateFileSystemEntries(directory))
            {
                SafePaths.RejectLinks(entry);
                if (!allowed.Contains(entry)) throw new UserError("The download stage contains files not listed in the Steam manifest.");
                if (Directory.Exists(entry)) directories.Push(entry);
            }
        }
    }

    internal sealed record ManifestFile(DepotManifest.FileData File, string Path);
    internal static List<ManifestFile> ValidateManifest(DepotManifest manifest, string root) =>
        ValidateFiles(manifest.Files ?? throw new UserError("The Steam manifest has no file list."), root);

    internal static List<ManifestFile> ValidateFiles(IEnumerable<DepotManifest.FileData> files, string root)
    {
        var paths = new Dictionary<string, bool>(StringComparer.OrdinalIgnoreCase);
        var result = new List<ManifestFile>();
        foreach (var file in files)
        {
            if (!string.IsNullOrEmpty(file.LinkTarget)) throw new UserError("Symbolic links in game manifests are not supported.");
            var directory = file.Flags.HasFlag(EDepotFileFlag.Directory);
            var path = SafePaths.Resolve(root, directory ? file.FileName.TrimEnd('/', '\\') : file.FileName);
            if (!paths.TryAdd(path, directory)) throw new UserError("The manifest contains duplicate or case-conflicting paths.");
            if (directory) continue;
            if (file.TotalSize > long.MaxValue || file.FileHash.Length != 20) throw new UserError("The manifest contains invalid file metadata.");
            ulong end = 0;
            foreach (var chunk in file.Chunks.OrderBy(c => c.Offset))
            {
                if (chunk.Offset != end || chunk.UncompressedLength is 0 or > 16777216 ||
                    chunk.CompressedLength > 33554432 || chunk.ChunkID is not { Length: 20 })
                    throw new UserError("The manifest contains invalid or overlapping chunks.");
                end = checked(end + chunk.UncompressedLength);
            }
            if (end != file.TotalSize) throw new UserError("The manifest chunk sizes do not match the file size.");
            result.Add(new(file, path));
        }
        foreach (var path in paths.Keys)
            for (var parent = Path.GetDirectoryName(path); parent != null && parent.Length >= root.Length; parent = Path.GetDirectoryName(parent))
                if (paths.TryGetValue(parent, out var directory) && !directory) throw new UserError("A manifest file is also used as a directory.");
        if (result.Count == 0) throw new UserError("The Steam manifest contains no game files.");
        return result;
    }

    internal static void PrepareStage(DownloadSpec spec)
    {
        SafePaths.RejectLinks(spec.Destination);
        var marker = Path.Combine(spec.Destination, SafePaths.Marker);
        SafePaths.RejectLinks(marker);
        if (Directory.Exists(spec.Destination) && Directory.EnumerateFileSystemEntries(spec.Destination).Any())
        {
            if (!File.Exists(marker)) throw new UserError("Downloads require a new staging directory; existing installations are never overwritten.");
            using var data = JsonDocument.Parse(File.ReadAllText(marker));
            var saved = data.RootElement;
            if (Wire.Number(saved, "protocol") != 1 || Wire.Number(saved, "app_id") != spec.AppId ||
                Wire.Number(saved, "depot_id") != spec.DepotId || Wire.Text(saved, "manifest_id") != spec.ManifestId.ToString())
                throw new UserError("This staging directory belongs to a different download.");
        }
        Directory.CreateDirectory(spec.Destination);
    }

    private static async Task WriteMarker(DownloadSpec spec, bool complete, CancellationToken token)
    {
        var marker = Path.Combine(spec.Destination, SafePaths.Marker);
        SafePaths.RejectLinks(marker);
        await File.WriteAllTextAsync(marker, JsonSerializer.Serialize(new
        {
            protocol = 1, app_id = spec.AppId, depot_id = spec.DepotId, manifest_id = spec.ManifestId.ToString(), complete
        }), token);
    }

    internal static async Task<bool> TryReuseFile(DepotManifest.FileData file, string destination, string parts,
        IEnumerable<string> sources, CancellationToken token)
    {
        foreach (var root in sources)
        {
            token.ThrowIfCancellationRequested();
            var source = SafePaths.Resolve(root, file.FileName);
            SafePaths.RejectLinks(source);
            string? temporary = null;
            try
            {
                if (!File.Exists(source) || (ulong)new FileInfo(source).Length != file.TotalSize) continue;
                // Keep the same read-only handle through hashing and copying. On
                // Windows this also excludes writers/deleters while it is open.
                await using var input = new FileStream(source, FileMode.Open, FileAccess.Read, FileShare.Read, 65536, true);
                if (!CryptographicOperations.FixedTimeEquals(await SHA1.HashDataAsync(input, token), file.FileHash)) continue;
                input.Position = 0;
                SafePaths.RejectLinks(parts);
                temporary = Path.Combine(parts, Guid.NewGuid().ToString("N"));
                await using (var output = new FileStream(temporary, FileMode.CreateNew, FileAccess.Write, FileShare.None, 65536, true))
                {
                    await input.CopyToAsync(output, token);
                    await output.FlushAsync(token);
                }
                if (!await IsVerified(temporary, file, token)) continue;
                token.ThrowIfCancellationRequested();
                SafePaths.RejectLinks(destination);
                File.Move(temporary, destination, overwrite: true);
                return true;
            }
            catch (Exception error) when (error is IOException or UnauthorizedAccessException)
            {
                // Missing, busy, or unreadable local inputs are optional. Steam
                // remains the authoritative fallback; never disclose source paths.
            }
            finally
            {
                if (temporary != null && File.Exists(temporary))
                {
                    SafePaths.RejectLinks(temporary);
                    File.Delete(temporary);
                }
            }
        }
        return false;
    }

    private static async Task<bool> IsVerified(string path, DepotManifest.FileData file, CancellationToken token)
    {
        if (!File.Exists(path) || (ulong)new FileInfo(path).Length != file.TotalSize) return false;
        await using var stream = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.Read, 65536, true);
        return CryptographicOperations.FixedTimeEquals(await SHA1.HashDataAsync(stream, token), file.FileHash);
    }
}
