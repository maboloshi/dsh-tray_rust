# DSH tray bridge

Companion plugin for `dsh-tray`, the Windows tray that hosts a local DSH web
service. It has one job: when someone other than the tray started the service,
the tray still gets the current login link.

## Why it exists

`dsh web` prints `dsh web: <url with token>` on stdout, and the tray reads that
line only for the child process it spawned. A service started elsewhere — a
terminal, dshvm, the desktop app — keeps its token to itself, so the tray can
only offer a bare URL that answers `401` until a 30-day cookie exists.

The token is generated in-process with `randomBytes(32)` and stored in a
`WeakMap`; there is no CLI flag, environment variable or config file for it.
The only supported way out is the `webserver/entry-url` emit, which this plugin
uses: it asks the host, and the authentication plugin answers with the URL that
carries the token.

## How it works

1. Wait until the web server is listening and the host can produce a token URL.
2. Write a pointer without the token:

   ```
   %USERPROFILE%\dsh-tray\<pid>.json
   {"v":1,"pid":1234,"pipe":"dsh-tray-bridge-v1-1234","port":3080,"startedAt":"…"}
   ```

3. Answer exactly one question over `\\.\pipe\dsh-tray-bridge-v1-<pid>`:

   ```
   request  {"v":1,"cmd":"session"}
   response {"v":1,"ok":true,"pid":1234,"port":3080,"url":"http://127.0.0.1:3080/?token=…"}
   ```

4. Remove the pointer and close the pipe when the plugin unloads, and prune
   pointers left behind by dead processes.

The pointer identifies the process by pid and port; it deliberately carries no
profile, because `DSH_PROFILE` can be inherited from a parent shell and go stale.

## Install

```powershell
dsh plugin --profile web add <path to this directory>
```

Or install it from the plugin market. Restart the service afterwards so the
plugin is composed into the profile.

## Limits

- Windows only: the transport is a named pipe.
- Answers `session` and nothing else. It executes no commands, opens no network
  connection, and never writes the token to disk.
- The pipe uses Node's default DACL (the current user, `SYSTEM`, Administrators);
  the plugin sets no custom security descriptor.
- The token changes whenever the service restarts, so a consumer must ask again
  after a restart instead of caching it.
- The bridge never gives up waiting for a startup. It polls every 250 ms while
  the service starts (for the first 60 s), then keeps retrying every 2 s for as
  long as the plugin stays loaded, so a web server or token plugin that becomes
  ready late is still picked up. The retry timers are unref'd, so they never
  keep the process alive.
- Useless without dsh-tray: nothing else reads the pointer or the pipe.

## 中文说明

这是 `dsh-tray` 托盘的配套插件，只解决一件事：**不是托盘启动的 dsh，托盘也能拿到带
token 的登录链接**。它在服务进程内通过官方路径 `webserver/entry-url` 取当前令牌，
写一份不含 token 的指针文件，再用命名管道只回答 `{"v":1,"cmd":"session"}`。
只在 Windows 上工作；不执行任何命令、不联网、不把 token 落盘；服务重启后 token 会变，
取用方必须重新询问。等待启动不会永久放弃：前 60 秒每 250 ms 轮询一次，之后每 2 s
重试一次，直到插件卸载为止。离开 dsh-tray 它没有任何用处。
