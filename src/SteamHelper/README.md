# Steam helper

This .NET 10 LTS process provides Steam authentication and verified depot downloads to
the native launcher. It uses SteamKit2 3.5.0 directly. It neither starts nor links
the former DepotDownloader-based launcher. Only CastleMiner Z (253430/253431) and
CastleMiner Warfare (675210/675211) are accepted.

Build and run offline checks:

```powershell
dotnet build src/SteamHelper/SteamHelper.csproj --artifacts-path <build-directory>
dotnet <build-directory>/bin/SteamHelper/debug/SteamHelper.dll --self-test
```

Publish `SteamHelper` for the target OS with `dotnet publish`. The native launcher
must retain this child process between login and downloads. Closing stdin or
sending `quit` cancels active work, logs off, and closes the process.

## Protocol 2

Requests and responses are UTF-8 JSON objects, one per line. Stdout contains only
protocol messages. Every request has an `id` string and a `command`. The helper
only sends a hello response after a hello request; it does not emit a startup
banner. A login or download occupies the process until its complete/error event.
The stdin loop remains available for challenge responses and cancellation.

- `hello`: responds `{id,type:"hello",protocol:2,...}`.
- `login`: fields `username`, `password`. Passwords travel through the private
  stdin pipe, never command-line arguments. Completion contains
  `type:"complete",operation:"login",username,refresh_token,steam_id,persona_name,avatar_hash`.
  The username is the canonical account name from Steam authentication.
- `login_qr`: advertised in `hello.operations`. Takes no account credentials and
  starts with status `code:"qr_started"` and `qr_session_ms` for the countdown.
  It emits `{id,type:"qr_challenge",qr_url}` with the Steam challenge URL. Replace
  the displayed code whenever Steam refreshes the challenge. If Steam closes an
  unapproved session, a status with `code:"qr_renewing"` clears the expired code
  until a new challenge arrives, while the original countdown continues. Completion uses
  the same fields as `login`. Keep the challenge URL out of logs and storage.
- `login_refresh`: fields `username`, `refresh_token`. Restores the launcher's
  saved session and returns the same login completion fields. The token is a
  secret, bounded to 16384 characters, and travels only through private pipes.
  A confirmed token rejection carries `code:"auth_expired"`; network errors and
  generic access restrictions do not prove token expiration.
- `auth_response`: fields `challenge_id`, `value`. Replies to an email or TOTP
  challenge. The challenge event contains the original login request ID,
  `type:"challenge"`, `method`, `challenge_id`, and `message`. Mobile approval
  uses method `approval`; approve in the Steam app without sending a response.
- `download`: fields `app_id` and `depot_id` (numbers), `manifest_id` (decimal
  string), `destination` (absolute staging directory), and optional `branch`
  (defaults to `public`). Completion contains `operation:"download"`.
- `cancel`: cancels the current operation. Its original ID receives an error
  event with `message:"Operation canceled."`; the cancel request gets a status.
- `quit`: exits. No additional confirmation event is sent.

Progress events carry `completed` and `total` byte counts and a `message`.
Before manifest retrieval, `total` is zero. Errors carry a user-readable
`message`; third-party exception strings, tokens, and credentials are not exposed.
An authenticated session lost while idle or downloading emits an unsolicited
`{id:"",type:"session",authenticated:false,message:...}` event. Handle this before
request-ID filtering, clear the signed-in UI, and require login again. Session
loss emits once and cancels active work; intentional shutdown/relogin emits none.
After successful login, own-account persona changes can emit
`{id:"",type:"profile",steam_id,persona_name,avatar_hash}`. Handle these before
request-ID filtering, but only for the currently signed-in SteamID. Avatar hashes
are lowercase 40-character SHA-1 hex strings or empty when unavailable. No URL or
image bytes are accepted from a login request. Fetch the corresponding Steam
avatar in the parent; missing profile data must not block sign-in. The initial
own-profile lookup waits at most two seconds, with later callbacks updating it.

## Authentication and download boundaries

The helper requests persistent authentication but does not write credentials or
tokens to disk. The parent stores the returned refresh token in the OS credential
vault and passes it to `login_refresh` on a later run. Passwords and Steam Guard
codes are never persisted. Steam controls access through the depot key and
manifest request code. Private branch-password authentication is not implemented.
Disconnected sessions require authentication again, possibly using the saved token.

The destination must be new/empty or contain this helper's matching
`.cm-launcher-download.json` ownership marker. The marker stores `protocol`,
`app_id`, `depot_id`, decimal `manifest_id`, and `complete`. It becomes true only
after the complete manifest has been downloaded and verified. The parent must
wait for the complete event and validate the marker before promoting the stage.
Existing installation directories are never adopted without that marker.

Manifest paths reject traversal, absolute paths, alternate data streams, links,
reserved names, case collisions, file/directory conflicts, and launcher-owned
metadata names. Chunk offsets must form the declared file size without gaps or
overlap. SteamKit verifies decompression and Adler32; this helper additionally
verifies chunk and file SHA-1. Network/checksum failures retry across CDN servers.
Matching completed files in a prior stage are verified before reuse.

Temporary chunks are written into an owned `.cm-launcher-parts` directory and
cleaned on ordinary cancellation. Abrupt process termination may leave a partial;
the helper refuses to mark that stage complete while partials or unexpected
files remain. Use a fresh stage in that case. It does not recursively delete old
stages or touch the user's installed game or saves.

## Dependencies and verification limits

SteamKit2 carries an LGPL 2.1 license notice. The build copies its notice, its
third-party notices, and the full LGPL 2.1 text into `third-party/`. Ship that
directory with the helper, retaining SteamKit2 as a replaceable library.
Official source and license: <https://github.com/SteamRE/SteamKit>.

Offline self-tests exercise protocol routing, malformed challenge handling,
cancellation of pending prompts, password non-disclosure, game/depot validation,
manifest path rules, chunk coverage, collision rejection, refresh-token validation,
expiration classification, own-profile filtering, and profile event ordering. They do not prove
real Steam login, Steam Guard approval, account ownership, download availability,
or Linux execution. Those require the corresponding live integration checks.
