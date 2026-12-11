using SteamKit2;
using SteamKit2.Authentication;

namespace CMLauncher.SteamHelper;

internal sealed class QrChallengeExpiredError : Exception;

internal sealed class SteamSession : IAsyncDisposable
{
    public SteamClient Client { get; } = new();
    public SteamApps Apps { get; }
    public SteamContent Content { get; }
    private readonly SessionState state;
    public bool LoggedOn => state.Authenticated;
    public void AnnounceLogin(Action complete) => state.AnnounceLogin(complete);
    private readonly SteamUser user;
    private readonly SteamFriends friends;
    private readonly UserProfile profile = new();
    private readonly TaskCompletionSource profileReceived = new(TaskCreationOptions.RunContinuationsAsynchronously);
    public string AccountName { get; private set; } = "";
    public string RefreshToken { get; private set; } = "";
    public ProfileSnapshot Profile => profile.Snapshot;
    private readonly CallbackManager callbacks;
    private readonly CancellationTokenSource stopped = new();
    private readonly Task pump;
    private readonly TaskCompletionSource connected = new(TaskCreationOptions.RunContinuationsAsynchronously);
    private readonly TaskCompletionSource<EResult> authenticated = new(TaskCreationOptions.RunContinuationsAsynchronously);

    public SteamSession(Action<string> sessionLost, Action<ProfileSnapshot> profileChanged)
    {
        state = new SessionState(sessionLost);
        Apps = Client.GetHandler<SteamApps>()!;
        Content = Client.GetHandler<SteamContent>()!;
        user = Client.GetHandler<SteamUser>()!;
        friends = Client.GetHandler<SteamFriends>()!;
        callbacks = new CallbackManager(Client);
        callbacks.Subscribe<SteamClient.ConnectedCallback>(_ => connected.TrySetResult());
        callbacks.Subscribe<SteamUser.LoggedOnCallback>(result =>
        {
            if (result.Result == EResult.OK) state.SignedIn();
            authenticated.TrySetResult(result.Result);
        });
        callbacks.Subscribe<SteamUser.AccountInfoCallback>(_ =>
        {
            if (Client.SteamID is not { } ownId) return;
            if (profile.Update(ownId.ConvertToUInt64(), ownId.ConvertToUInt64(), friends.GetPersonaName(), null))
                state.AnnounceProfile(() => profileChanged(profile.Snapshot));
        });
        callbacks.Subscribe<SteamFriends.PersonaStateCallback>(result =>
        {
            if (Client.SteamID is not { } ownId) return;
            if (profile.Update(ownId.ConvertToUInt64(), result.FriendID.ConvertToUInt64(),
                result.StatusFlags.HasFlag(EClientPersonaStateFlag.PlayerName) ? result.Name : null,
                result.AvatarHash))
                state.AnnounceProfile(() => profileChanged(profile.Snapshot));
            if (result.FriendID == ownId) profileReceived.TrySetResult();
        });
        callbacks.Subscribe<SteamUser.LoggedOffCallback>(_ => state.Lost("Steam signed out. Sign in again to download."));
        callbacks.Subscribe<SteamClient.DisconnectedCallback>(_ =>
        {
            state.Lost("Steam disconnected. Sign in again to download.");
            connected.TrySetException(new UserError("Steam disconnected before sign-in."));
            authenticated.TrySetException(new UserError("Steam disconnected during sign-in."));
        });
        pump = Task.Run(() =>
        {
            try
            {
                while (!stopped.IsCancellationRequested) callbacks.RunWaitCallbacks(TimeSpan.FromMilliseconds(100));
            }
            catch (Exception)
            {
                state.Lost("The Steam connection stopped. Sign in again to download.");
                connected.TrySetException(new UserError("Steam callback processing stopped."));
                authenticated.TrySetException(new UserError("Steam callback processing stopped."));
            }
        });
    }

    public async Task Login(string username, string password, IAuthenticator authenticator, CancellationToken cancellation)
    {
        using var timeout = CancellationTokenSource.CreateLinkedTokenSource(cancellation, state.Disconnected);
        timeout.CancelAfter(TimeSpan.FromMinutes(5));
        var token = timeout.Token;
        Client.Connect();
        await connected.Task.WaitAsync(TimeSpan.FromSeconds(30), token);
        var session = await Client.Authentication.BeginAuthSessionViaCredentialsAsync(new AuthSessionDetails
        {
            Username = username,
            Password = password,
            DeviceFriendlyName = "CastleMiner Launcher",
            IsPersistentSession = true,
            Authenticator = authenticator
        }).WaitAsync(token);
        var result = await session.PollingWaitForResultAsync(token);
        await LogOn(result.AccountName, result.RefreshToken, false, token);
    }

    public async Task LoginRefresh(string username, string refreshToken, CancellationToken cancellation)
    {
        AuthValidation.ValidateRefresh(username, refreshToken);
        using var timeout = CancellationTokenSource.CreateLinkedTokenSource(cancellation, state.Disconnected);
        timeout.CancelAfter(TimeSpan.FromSeconds(45));
        Client.Connect();
        await connected.Task.WaitAsync(TimeSpan.FromSeconds(30), timeout.Token);
        await LogOn(username, refreshToken, true, timeout.Token);
    }

    public async Task LoginQr(Action<string> showCode, CancellationToken cancellation)
    {
        using var timeout = CancellationTokenSource.CreateLinkedTokenSource(cancellation, state.Disconnected);
        var token = timeout.Token;
        Client.Connect();
        await connected.Task.WaitAsync(TimeSpan.FromSeconds(30), token);
        var session = await Client.Authentication.BeginAuthSessionViaQRAsync(new AuthSessionDetails
        {
            DeviceFriendlyName = "CastleMiner Launcher",
            IsPersistentSession = true
        }).WaitAsync(token);
        void PublishCode()
        {
            if (!token.IsCancellationRequested) showCode(session.ChallengeURL);
        }
        session.ChallengeURLChanged = PublishCode;
        AuthPollResult result;
        try
        {
            PublishCode();
            result = await session.PollingWaitForResultAsync(token).WaitAsync(token);
        }
        catch (OperationCanceledException) when (!cancellation.IsCancellationRequested && state.Disconnected.IsCancellationRequested)
        {
            // Steam can drop the connection before a QR sign-in is approved.
            throw new QrChallengeExpiredError();
        }
        catch (AuthenticationException error) when (error.Result == EResult.Expired)
        {
            throw new QrChallengeExpiredError();
        }
        finally { session.ChallengeURLChanged = null; }
        await LogOn(result.AccountName, result.RefreshToken, false, token);
    }

    private async Task LogOn(string username, string refreshToken, bool restoring, CancellationToken token)
    {
        user.LogOn(new SteamUser.LogOnDetails
        {
            Username = username,
            AccessToken = refreshToken,
            ShouldRememberPassword = true
        });
        // A rejected token may be followed immediately by a disconnect. Prefer
        // the actual server result over that cancellation so expiration is not lost.
        EResult status;
        try { status = await authenticated.Task.WaitAsync(TimeSpan.FromSeconds(30), token); }
        catch (OperationCanceledException) when (authenticated.Task.IsCompletedSuccessfully)
        { status = authenticated.Task.Result; }
        if (status != EResult.OK)
        {
            if (restoring && AuthValidation.IsExpired(status)) throw new AuthExpiredError();
            throw new UserError($"Steam sign-in failed: {status}.");
        }
        token.ThrowIfCancellationRequested();
        AccountName = username;
        RefreshToken = refreshToken;
        if (Client.SteamID is { } ownId)
        {
            profile.Update(ownId.ConvertToUInt64(), ownId.ConvertToUInt64(), friends.GetPersonaName(), null);
            friends.RequestFriendInfo(ownId, EClientPersonaStateFlag.PlayerName | EClientPersonaStateFlag.Presence);
            // Avatar/profile delivery must not make successful authentication hang.
            try { await profileReceived.Task.WaitAsync(TimeSpan.FromSeconds(2), token); }
            catch (TimeoutException) { }
        }
    }

    public async ValueTask DisposeAsync()
    {
        state.Stop();
        RefreshToken = "";
        user.LogOff();
        Client.Disconnect();
        stopped.Cancel();
        try { await pump; } catch (Exception) { /* Shutdown must not leak third-party diagnostics. */ }
        stopped.Dispose();
        state.Dispose();
    }
}

internal sealed class SessionState(Action<string> sessionLost) : IDisposable
{
    private readonly CancellationTokenSource disconnected = new();
    private readonly object gate = new();
    private bool signedIn;
    private bool stopping;
    private bool lost;
    private bool announced;
    public bool Authenticated { get { lock (gate) return signedIn; } }
    public CancellationToken Disconnected => disconnected.Token;
    public void SignedIn()
    {
        lock (gate) { if (!lost && !stopping) signedIn = true; }
    }
    public void AnnounceLogin(Action complete)
    {
        lock (gate)
        {
            if (!signedIn || lost || stopping) throw new UserError("Steam disconnected during sign-in.");
            complete();
            announced = true;
        }
    }
    public void AnnounceProfile(Action notify)
    {
        lock (gate) { if (signedIn && announced && !lost && !stopping) notify(); }
    }
    public void Lost(string message)
    {
        bool notify;
        lock (gate)
        {
            notify = signedIn && announced && !stopping;
            signedIn = false;
            lost = true;
        }
        disconnected.Cancel();
        if (notify) sessionLost(message);
    }
    public void Stop()
    {
        lock (gate) { stopping = true; signedIn = false; lost = true; }
        disconnected.Cancel();
    }
    public void Dispose() => disconnected.Dispose();
}
