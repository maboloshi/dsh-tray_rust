# dsh-tray bridge

Host half of the [dsh-tray](../../README.md) token bridge. It runs inside the
DSH web service process, asks the host for the current login URL, and answers
that URL over a local named pipe. The token is never written to disk: the
pointer file only carries `pid`, `pipe`, `port`, `startedAt` (no profile/home,
which can go stale in the inherited environment).

## Install (prototype)

```powershell
dsh plugin --profile web add <path to this directory>
```

The package declares `dsh.bundle.patch`, so `dsh plugin` adds it to
`dsh.profile.bundles`. Restart the service afterwards.

## Compatibility

<!-- bridge-compat:start -->
`engines.dsh` accepts `>=0.2.0-rc.1 <0.5.0-0`. Run the `bridge-follow` workflow
(`.github/workflows/bridge-follow.yml`) manually with a dsh version to
verify the bridge against it (unit tests plus a real `dsh web` smoke
test). A version that breaks the host API fails the check and is not
committed.
<!-- bridge-compat:end -->

The host API the bridge relies on is `webApp.getAdvertisedUrl()`, the
`webserver/entry-url` emit, and `webServer.port`. dsh 0.3.0-alpha.1 also
enforces `engines.dsh` on install, so the range must admit a release before it
can be added to a profile.

## Contract

```
pointer  %USERPROFILE%\dsh-tray\<pid>.json
  {"v":1,"pid":1234,"pipe":"dsh-tray-bridge-v1-1234","port":3080,
   "startedAt":"..."}

pipe     \\.\pipe\dsh-tray-bridge-v1-<pid>
request  {"v":1,"cmd":"session"}
response {"v":1,"ok":true,"pid":1234,"port":3080,"url":"http://127.0.0.1:3080/?token=..."}
```

`DSH_TRAY_BRIDGE_DIR` overrides the pointer directory (used by the tests).

The pipe answers `session` only; it executes no commands, opens no network
connection and logs no URL. Node creates it with the default named-pipe DACL
(owner, `SYSTEM`, Administrators). Before the service is ready it retries every
250 ms for the first minute, then every 2 s until the plugin unloads; it never
gives up while the process lives.

## Tests

```powershell
node --test test/
```

The tests drive `apply()` with a mock host context, so they need no running
service.
