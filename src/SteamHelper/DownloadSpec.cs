using System.Text.Json;

namespace CMLauncher.SteamHelper;

internal sealed record DownloadSpec(uint AppId, uint DepotId, ulong ManifestId, string Branch, string Destination)
{
    public string[] ReuseSources { get; init; } = [];

    public static DownloadSpec Parse(JsonElement request)
    {
        var app = Wire.Number(request, "app_id");
        var depot = Wire.Number(request, "depot_id");
        if (!((app == 253430 && depot == 253431) || (app == 675210 && depot == 675211)))
            throw new UserError("Unsupported game/depot pair.");
        if (!ulong.TryParse(Wire.Text(request, "manifest_id", 20), out var manifest) || manifest == 0)
            throw new UserError("Invalid manifest ID.");
        var branch = Wire.OptionalText(request, "branch", "public");
        if (branch.Length is < 1 or > 128 || branch.Any(char.IsControl)) throw new UserError("Invalid branch name.");
        var destination = Wire.Text(request, "destination");
        if (!Path.IsPathFullyQualified(destination)) throw new UserError("Download destination must be an absolute staging path.");
        destination = Path.GetFullPath(destination);
        if (destination.TrimEnd(Path.DirectorySeparatorChar) == Path.GetPathRoot(destination)?.TrimEnd(Path.DirectorySeparatorChar))
            throw new UserError("A filesystem root cannot be a staging directory.");
        var sources = new List<string>();
        if (request.TryGetProperty("reuse_sources", out var reuse))
        {
            if (reuse.ValueKind != JsonValueKind.Array || reuse.GetArrayLength() > 128)
                throw new UserError("Reuse sources must be an array of at most 128 directories.");
            foreach (var value in reuse.EnumerateArray())
            {
                if (value.ValueKind != JsonValueKind.String || value.GetString() is not { Length: > 0 and <= 4096 } source ||
                    !Path.IsPathFullyQualified(source))
                    throw new UserError("Reuse sources must be absolute directory paths.");
                source = Path.GetFullPath(source);
                SafePaths.RejectLinks(source);
                sources.Add(source);
            }
        }
        return new(app, depot, manifest, branch, destination) { ReuseSources = sources.Distinct().ToArray() };
    }
}

internal static class SafePaths
{
    public const string Marker = ".cm-launcher-download.json";
    public const string Parts = ".cm-launcher-parts";
    public static string Resolve(string root, string manifestName)
    {
        var name = manifestName.Replace('\\', '/');
        if (string.IsNullOrWhiteSpace(name) || name.StartsWith('/') || name.Contains(':'))
            throw new UserError("The manifest contains an unsafe filename.");
        var parts = name.Split('/');
        foreach (var part in parts)
        {
            var device = part.Split('.')[0].ToUpperInvariant();
            if (part.Length == 0 || part is "." or ".." || part.EndsWith('.') || part.EndsWith(' ') ||
                part.Any(c => char.IsControl(c) || "<>\"|?*".Contains(c)) ||
                device is "CON" or "PRN" or "AUX" or "NUL" or "CONIN$" or "CONOUT$" ||
                (device.Length == 4 && (device.StartsWith("COM") || device.StartsWith("LPT")) &&
                    (char.IsDigit(device[3]) || device[3] is '\u00b9' or '\u00b2' or '\u00b3')))
                throw new UserError("The manifest contains an unsafe filename.");
        }
        if (parts[0].Equals(Marker, StringComparison.OrdinalIgnoreCase) || parts[0].Equals(Parts, StringComparison.OrdinalIgnoreCase))
            throw new UserError("The manifest uses a reserved launcher filename.");
        var path = Path.GetFullPath(Path.Combine(root, Path.Combine(parts)));
        var prefix = Path.GetFullPath(root).TrimEnd(Path.DirectorySeparatorChar) + Path.DirectorySeparatorChar;
        if (!path.StartsWith(prefix, OperatingSystem.IsWindows() ? StringComparison.OrdinalIgnoreCase : StringComparison.Ordinal))
            throw new UserError("The manifest path leaves its staging directory.");
        return path;
    }

    public static void RejectLinks(string path)
    {
        var current = new FileInfo(Path.GetFullPath(path));
        for (FileSystemInfo? entry = current; entry != null; entry = new DirectoryInfo(Path.GetDirectoryName(entry.FullName) ?? entry.FullName))
        {
            if ((entry.Exists || entry.LinkTarget != null) && (entry.Attributes & FileAttributes.ReparsePoint) != 0)
                throw new UserError("Download paths cannot contain symbolic links or junctions.");
            if (Path.GetPathRoot(entry.FullName) == entry.FullName) break;
        }
    }
}
