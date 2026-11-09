using SteamKit2;

namespace CMLauncher.SteamHelper;

internal sealed record ProfileSnapshot(string SteamId, string PersonaName, string AvatarHash);

internal sealed class UserProfile
{
    private readonly object gate = new();
    private ProfileSnapshot value = new("", "", "");
    public ProfileSnapshot Snapshot { get { lock (gate) return value; } }

    public bool Update(ulong ownId, ulong senderId, string? name, byte[]? avatar)
    {
        if (ownId == 0 || ownId != senderId) return false;
        lock (gate)
        {
            var updated = new ProfileSnapshot(ownId.ToString(System.Globalization.CultureInfo.InvariantCulture),
                name is null ? value.PersonaName : new string(name.Where(c => !char.IsControl(c)).Take(256).ToArray()),
                avatar is null || avatar.Length == 0 ? value.AvatarHash : NormalizeAvatar(avatar));
            if (updated == value) return false;
            value = updated;
            return true;
        }
    }

    internal static string NormalizeAvatar(byte[]? avatar) =>
        avatar is { Length: 20 } && avatar.Any(b => b != 0) ? Convert.ToHexString(avatar).ToLowerInvariant() : "";
}

internal static class AuthValidation
{
    public static void ValidateRefresh(string username, string token)
    {
        if (string.IsNullOrWhiteSpace(username) || username.Length > 256 ||
            string.IsNullOrEmpty(token) || token.Length > 16384 || token.Any(char.IsWhiteSpace) || token.Any(char.IsControl))
            throw new UserError("Saved Steam sign-in is invalid. Sign in again.");
    }

    // Only explicit credential rejections invalidate a saved login. Temporary
    // network errors and account restrictions do not prove token expiration.
    public static bool IsExpired(EResult result) => result is EResult.InvalidPassword or EResult.Expired
        or EResult.Revoked or EResult.InvalidSignature or EResult.CachedCredentialInvalid;
}
