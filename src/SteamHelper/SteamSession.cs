using SteamKit2;
using SteamKit2.Authentication;

namespace CMLauncher.SteamHelper;

internal sealed class SteamSession : IAsyncDisposable
{
    public SteamClient Client { get; } = new();
    public SteamApps Apps { get; }
    public SteamContent Content { get; }
    private readonly SessionState state;
    public bool LoggedOn => state.Authenticated;
    public void AnnounceLogin(Action complete) => state.AnnounceLogin(complete);
    private readonly SteamUser user;
    private readonly CallbackManager callbacks;
    private readonly CancellationTokenSource stopped = new();
    private readonly Task pump;
    private readonly TaskCompletionSource connected = new(TaskCreationOptions.RunContinuationsAsynchronously);
    private readonly TaskCompletionSource<EResult> authenticated = new(TaskCreationOptions.RunContinuationsAsynchronously);

    public SteamSession(Action<string> sessionLost)
    {
        state = new SessionState(sessionLost);
        Apps = Client.GetHandler<SteamApps>()!;
        Content = Client.GetHandler<SteamContent>()!;
        user = Client.GetHandler<SteamUser>()!;
        callbacks = new CallbackManager(Client);
        callbacks.Subscribe<SteamClient.ConnectedCallback>(_ => connected.TrySetResult());
        callbacks.Subscribe<SteamUser.LoggedOnCallback>(result =>
        {
            if (result.Result == EResult.OK) state.SignedIn();
            authenticated.TrySetResult(result.Result);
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
            IsPersistentSession = false,
            Authenticator = authenticator
        }).WaitAsync(token);
        var result = await session.PollingWaitForResultAsync(token);
        user.LogOn(new SteamUser.LogOnDetails
        {
            Username = result.AccountName,
            AccessToken = result.RefreshToken,
            ShouldRememberPassword = false
        });
        var status = await authenticated.Task.WaitAsync(TimeSpan.FromSeconds(30), token);
        if (status != EResult.OK) throw new UserError($"Steam sign-in failed: {status}.");
    }

    public async ValueTask DisposeAsync()
    {
        state.Stop();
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
