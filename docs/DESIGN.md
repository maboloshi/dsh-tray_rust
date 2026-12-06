# dsh-tray 设计

一个 Windows 原生托盘工具，用来托管本机 DeepSeek Harness（`dsh`）的 Web 服务。
形态对标 `mihomo-tray-rs`：单个 exe、无控制台、无 WebView、Win32 原生菜单。

## 1. 目标

- 托盘常驻，显示服务状态（停止 / 启动中 / 运行中 / 外部实例 / 重启中 / 失败）。
- 启动、停止、重启 `dsh`（默认 `web` profile），并保证不留孤儿 node 进程。
- 打开**带登录令牌**的 Web UI，而不是会 401 的裸地址。
- 兼容 dshvm：读它的版本注册表、跟随它的 `DSH_HOME`、发现它顺延后的端口。
- 开机自启、单实例、主题跟随系统、中英文界面。
- 退出语义按状态生成：自有服务可隐藏托盘（服务继续跑，进程留在后台）或退出并停止服务；
  外部实例只退出托盘（不碰外部服务）。

## 2. 非目标（v1）

- 会话列表、token 用量、任务完成/审批通知（P3，需桥接插件）。
- 模型、provider、插件、MCP 的管理。
- 远程 / SSH 模式。
- 非 Web profile（`tui`、`headless`）——它们没有端口和登录链接，托盘只剩进程启停，v1 不做。
- 独立的 Edge/Chrome 应用窗口（P2）。
- 自更新。
- dshvm 自身的安装/升级，以及 dshvm 历史版本的删除与磁盘清理。

## 3. 关键事实

这些事实决定了整个架构，改动前先复核版本。

1. `dsh web` 启动后打印一行 `dsh web: <带 token 的 URL>`（`dsh-web-app/lib/index.js`）。
2. 登录令牌由服务进程内 `randomBytes(32)` 生成并存在 `WeakMap`，**没有** CLI/env/配置入口，
   进程重启即换新（`dsh-client-connection/lib/index.js`）。所以“自己生成固定 token”不可行。
3. 未认证请求返回 `401`：旧版是固定文案 `dsh web authentication required; ...`，
   0.2.3 起改成登录页（`<dsh-device-pairing>`，英文标题 `Connect to this Host`）。
   两者都算“这是 DSH”的端口指纹；标记出现在 HTML 约 2KB 之后，读取窗口要够大。
4. cookie 默认 30 天，且按 `host:port` 绑定；端口一变，旧 cookie 失效。
5. dshvm 在端口被占用时会自动改用下一个空闲端口，并打印
   `dshvm: port in use - using <port>`。托盘必须自己选口并显式 `--port`。
6. dshvm 状态文件：`~/.dsh-versions/{versions.json,active.txt,current-bin.txt,active-data.txt}`。
   `active-data.txt` 存在时，`dshvm exec` 用它覆盖 `DSH_HOME`。
7. `dshvm install` 只安装/注册，不切换版本；`dshvm use` 才切换，且运行中的会话保持旧版本。
8. `bin.js` 有两种布局：npm 的 `@deepseek-ai/dsh/lib/bin.js` 和 dshvm 的
   `<version>/apps/cli/lib/bin.js`；进程指纹两种都要认，否则 dshvm 装的 dsh 会被当成陌生程序。
9. dshvm 用 `dsh.node`（留空则 PATH）找 `node.exe`；`dshvm.js` 依次在 node 同目录、PATH、
   `%APPDATA%\npm` 下找 `node_modules/@dsh-so/dshvm/bin/dshvm.js`，始终 `node dshvm.js`
   直跑，不经过 `.cmd` / PowerShell shim。`DSHVM_HOME` 覆盖默认的 `~/.dsh-versions`。

## 4. 形态：launcher，而不是 sidecar

托盘是服务的**父进程**（launcher 模型），不是插件里的子进程：

- 托盘能启动一个“当前没有运行”的服务；
- 服务崩溃或自重启后，托盘仍在；
- 服务被托盘放进 Job Object，托盘被强杀时系统会一并收走 node 子树。

已有的 sidecar 方案（插件启动托盘）在服务停止后无法可靠地重新启动服务，不采用。
桥接插件只负责“把登录链接交给托盘”，不承担启停。

## 5. 状态机

```
Stopped ──start()──> Starting { pid, deadline }
                        ├─ 抓到 URL ─────────> Running { owned: true, has_token: true }
                        ├─ 端口就绪但无 URL ─> Running { owned: true, has_token: false }
                        ├─ 进程退出 ─────────> Failed { reason }
                        └─ 超时 ─────────────> Failed { reason: Timeout }

Stopped/Unmanaged/External ──发现 dsh + allow_external──> External（只读）
Stopped/Unmanaged ──发现 dsh + allow_external=false──> Unmanaged（未接管，Open 仍可用）
Running ──stop()──────> Stopped
Running ──进程消失────> Restarting（8s 窗口，Job 保持打开）
Restarting ──发现新后端──> Running（在原 Job 里重新认领）
Restarting ──窗口超时────> Failed / Stopped（按 restart.on_exit，并清掉 Job 里遗留进程）
```

规则：

- 托盘自己发起的 stop/restart 会先置 `stop_requested`，其后的退出事件**不**触发自动拉起。
- `restart.on_exit: on_crash`（默认）只在“未请求停止 + 非 0 退出 / 端口先消失”时生效。
- 正常退出码 0 且没有接替进程 → `Stopped`，不自动拉起。
- 启动超时默认 60s；超时后保留最后 40 行日志供查看。
- 外部发现默认关闭（`dsh.allow_external: false`）：端口上已有别人启动的 dsh 时状态为
  `Unmanaged`（不是失败），不后台轮询桥接；「打开 Web UI」点击时现场取 token
  （桥接 → 令牌缓存 → 裸地址），只是不能对它启停/重启。开启 `allow_external` 后为
  `External`（只读认领）。
- 非 dsh 程序占用端口才是 `Failed`（端口冲突），并每 30s 重试一次指纹，避免服务启动中的
  503/超时被永久误判。
- **隐藏托盘（服务继续运行）**：移除图标，但托盘进程、Job、stdout/stderr 管道都保留；
  再次启动 exe 会把图标显示回来。托盘进程若被强杀，Job 仍会收走 dsh。
- 隐藏只对自有服务成立（`is_owned()`）；隐藏期间一旦不再拥有服务（外部实例或服务消失），
  图标会自动显示回来，不留不可达的后台进程。
- 只读状态（`External` / `Unmanaged`）的退出就是退出：不隐藏、不调用 `Server::stop()`
  （它会 `TerminateJobObject` / `TerminateProcess`），只释放句柄后 `DestroyWindow`。
- 服务从不脱离托盘进程，因此不存在跨进程交接记录。

## 6. 模块划分

```
src/
  main.rs            单实例、窗口与消息循环入口
  app.rs             托盘回调、菜单动作、状态刷新
  control.rs         控制面命名管道 + CLI（JSON Lines）
  state.rs           ServerState / Status / 状态迁移
  settings.rs        tray.yml 极简 YAML 解析
  i18n.rs            zh-CN / en 文案
  icon.rs            GDI/DIB 直接绘制状态图标
  instance.rs        命名互斥
  paths.rs           配置/日志/缓存路径，%NAME% 展开，实例级状态目录
  dsh/
    mod.rs
    target.rs        解析 node.exe + bin.js + DSH_HOME
    server.rs        子进程、Job、stdout 抓 URL、运行中日志轮转
    versions.rs      dshvm 注册表读取（P2）
    discover.rs      端口枚举 + 401 指纹（P2）
    token.rs         DPAPI 缓存（P2）
    bridge.rs        桥接插件指针 + 管道（P2）
  win/
    mod.rs           隐藏窗口、托盘图标、消息循环、主题
    menu.rs          弹出菜单构建与动作映射
    autostart.rs     HKCU Run
    shell.rs         ShellExecuteW
```

## 7. 启动 / 停止 / 重启

启动：

1. 解析目标（见 §8）。
2. 选端口：从 `dsh.port` 开始，绑定 `127.0.0.1` 试占，顺延最多 100 个。
3. `node <bin.js> --profile <profile> --no-open --port <port>`，`CREATE_NO_WINDOW`，
   stdout/stderr 重定向；设置 dshvm 的 `DSH_HOME`。
4. 创建 Job Object（`KILL_ON_JOB_CLOSE`），`AssignProcessToJobObject`。
5. 读线程逐行落日志（运行中按 `logs.max_bytes` / `logs.keep` 轮转，token URL 脱敏），
   解析 `dsh web: ` 行得到 token URL（只在内存 + DPAPI 缓存）。
6. 端口就绪即进入 Running；带 token 的 URL 由读线程随后补上（`dsh web` 在插件
   loader 结算后才打印，可能晚于端口就绪）。

托盘启动时按 `dsh.auto_start`（默认 true）尝试拉起服务；`ui.open_on_start`（默认 true）
在服务可用后打开 Web UI。自动启动失败只更新图标和菜单提示，不弹阻塞对话框；用户主动
「启动服务」失败才弹窗。「打开 Web UI」的等待从**就绪时刻**起算（2s 宽限），先等 token
URL，迟到或始终不来才回落裸地址——固定从点击起算会在冷启动时让首次打开拿到 401 裸地址。

停止：

- `TerminateJobObject` 结束整棵子树；`kill()` 作为 Job 分配失败时的兜底；等待句柄最多 5s
  （绝不无限阻塞 UI 线程）；关闭 Job；状态回 Stopped。
- 不做优雅信号：Windows 上没有可靠的跨进程 Ctrl+C 投递；DSH 会话按条落盘，重启可恢复。
  若实测发现丢数据，再设计“先空闲再停”的路径。

重启：stop + start，并重新抓取 token；自重启产生的接替进程在原 Job 里认领，窗口结束时
仍未出现的，Job 会被清理掉，避免遗留子进程。

隐藏托盘：只 `NIM_DELETE`，不 `DestroyWindow`、不关闭 Job/管道。这是「服务继续运行」的
正确实现方式；否则托盘退出时关闭 stdout 读端，dsh 下一次写日志就会 EPIPE 退出。
只在 `is_owned()` 时提供。

退出（只读状态）：`Server::release_for_exit()` 关掉 adopted 句柄，Job 若意外非空先清掉
`KILL_ON_JOB_CLOSE` 再关，然后 `DestroyWindow`；不经过 `stop()`，外部服务继续跑。

## 8. 目标解析

优先级：

1. `dsh.command`（显式 bin.js 路径）+ `dsh.node`；
2. dshvm `current-bin.txt`，`DSH_HOME` 取 `active-data.txt`（若存在）；
3. npm 全局安装（`%APPDATA%\npm\node_modules\@deepseek-ai\dsh\lib\bin.js`）；
4. npx 缓存（`%LOCALAPPDATA%\npm-cache\_npx\*\node_modules\...`）。

不按 PATH 上的 `dsh` 反推（避免误用 `.cmd`/`.ps1` shim）；总是 spawn
`node.exe + bin.js`。

`home + profile` 的**实际解析值**（不是原始配置）决定实例 key：
单实例互斥、控制面管道、令牌缓存、日志目录都用同一个 key，所以 dshvm 的
`active-data.txt` 变化会得到一套新的隔离状态。

## 9. 令牌获取（三条路）

1. **stdout 抓取（v1 默认）**：托盘自己启动时最可靠。
2. **DPAPI 缓存（v1）**：`%LOCALAPPDATA%\dsh-tray\<instance-key>\session.bin`，
   保存 `{pid, process_start_time, port, url}`；托盘重启后校验 PID + 启动时间仍匹配则复用。
   服务重启即失效。
3. **桥接插件（P2）**：插件在服务进程内 emit `webserver/entry-url`，由
   `authentication-token` 插件把 `BrowserAuth.authenticatedUrl(base)` 填回来，
   再经命名管道交给托盘；只写不含 token 的指针文件。

周期性的桥接/缓存重试在后台线程执行，UI 线程不等待；用户主动 Open 外部实例时仍会现场
查询一次（最多约 1s）。任何“已运行但还没有 token”的状态（Running/External，包括自重启
认领的接替进程）都每 10s 后台重试一次，成功后刷新图标；外部实例不把 token 写进缓存。

## 10. 桥接插件契约（原型）

取 token 只有一条官方路径：插件 `inject: ['webServer', 'webApp']`，向 `webServer`
emit `webserver/entry-url`（`@mode emit`，`packages/host/webserver/src/index.ts`），
监听者 `packages/host/authentication-token/src/index.ts` 用
`BrowserAuth.authenticatedUrl(base)` 把带 token 的 URL push 进 entries。
`connection.authenticatedUrl` 不存在，`webApp.getAdvertisedUrl()` 只给干净 base URL。

```
指针（无 token）：%USERPROFILE%\dsh-tray\<pid>.json
  {"v":1,"pid":1234,"pipe":"dsh-tray-bridge-v1-1234","port":3080,"startedAt":"..."}

管道：\\.\pipe\dsh-tray-bridge-v1-<pid>   默认 DACL（owner + SYSTEM + Administrators）
请求：{"v":1,"cmd":"session"}
应答：{"v":1,"ok":true,"pid":1234,"port":3080,"url":"http://127.0.0.1:3080/?token=..."}
```

指针里不放 profile：服务的 `DSH_PROFILE` 可能来自父进程环境而失准，托盘用 pid + 端口识别实例，
profile 由进程指纹（§3.8）保证。托盘校验：`v` 一致、PID 与端口等于发现的实例、管道名必须是
`dsh-tray-bridge-v1-<pid>`、应答 pid/port 一致、URL 为 loopback 且 `url_matches(port)`。
任一不符即丢弃并回退 DPAPI 缓存。token 进程级生成、重启必换；托盘不落盘，实例变了就重问。

桥接插件在服务就绪前每 250ms 询问一次，60s 后改为每 2s 持续重试（直到插件卸载），
不会因为启动慢而永久保持 idle。

桥接插件能力边界：只读、只回答 session、不执行命令、不联网、不落盘 token。

## 11. 托盘图标

外圈 = 服务状态，中心点 = 是否有可用 token；按当前 `SM_CXSMICON` 直接渲染像素。

| 状态 | 外圈 | 中心 | Tooltip |
|---|---|---|---|
| 已停止 | 灰 `#9AA0A6` | 无 | `DSH 已停止 · 点击启动` |
| 启动中 | 琥珀 `#E0A02C` | 实心点 | `正在启动… :3080` |
| 运行中（自有） | 绿 `#2EAE5E` | 实心 | `运行中 · 0.2.1-rc.2 · :3080 · 12m` |
| 运行中（外部只读） | 蓝 `#1A73E8` | 空心 | `运行中（外部）· 无登录令牌` |
| 运行中（外部未接管） | 蓝 `#1A73E8` | 空心 | `运行中（外部）· 未接管` |
| 重启中 | 琥珀 | 实心点 | `正在重启…` |
| 失败 | 红 `#D64A4A` | 叉 | `启动失败 · 查看日志` |

Explorer 重启后响应 `TaskbarCreated` 重新注册；图标按当前 `SM_CXSMICON` 现画。
token 状态变化会立即刷新；uptime 每分钟刷新一次 tooltip。隐藏托盘时不保留图标，
再次显示时强制重画。tooltip 是 shell 的单行 127 单元缓冲：状态行只放状态、配置、
版本、端口与 uptime/无令牌，失败原因不塞进去；超出缓冲时按 UTF-16 单元截断并以 `…`
收尾，不会从词中间切断。

## 12. 菜单

```
DSH · 运行中 · web · 0.2.1-rc.2 · :3080     [禁用]
打开 Web UI
────────
启动 / 停止 / 重启
查看日志 ▶  打开日志 / 打开所在目录
────────
开机自启 ✓
更多 ▶  重载配置 / 打开 tray.yml / 打开 DSH 配置目录
        DSH 版本 ▶  已安装版本（当前打勾）/ 检查更新 / 安装更新
        关于
退出 ▶  按状态生成，见下
```

菜单条目不能折行，所以状态行只留一行摘要（失败原因不拼在它后面），
完整说明放在其下的禁用行里，按 56 列（CJK 记 2 列）、优先在 `；`/`;` 断开折成多行，
只读说明与「隐藏后可再次运行 exe 恢复图标」同样走这条折行路径。

左键（`NIN_SELECT` / `NIN_KEYSELECT`）直接打开 Web UI，服务未运行会先启动；
右键（`WM_CONTEXTMENU`）才弹菜单。再启动一次 exe 时，若互斥名已被占用，就通过控制面
`show` 把隐藏的图标显示回来，而不是静默退出。

「DSH 版本」子菜单只在检测到 dshvm 时列出 `versions.json` 的已安装版本；`pinned` 渠道下
更新项置灰。状态栏与「关于」里的版本、端口、配置路径都来自当前实例。

「重载配置」随时可用：它重读启动时解析出的那一份 `tray.yml`，不重新解析配置文件路径。
可见变化的项立即重画菜单/图标；需要新进程的项在界面上说明何时生效（见 §14）。

退出子菜单（`exit_plan`，纯函数，有单测）：

| 状态 | 条目 |
|---|---|
| 自有（启动中 / 运行中 / 重启中） | 隐藏托盘（服务继续运行）+ 退出并停止服务，另加一行「再次运行 dsh-tray.exe 可恢复图标」 |
| 外部 / 未接管 | 退出（不停止外部服务） |
| 已停止 / 失败 | 退出 |

隐藏那个条目旁边用一行禁用说明代替气泡：气泡会随 `NIM_DELETE` 一起消失。

外部实例时“打开 Web UI”可用但会提示无令牌；启动/停止/重启三项置灰，
并在菜单里补一行只读说明，避免看起来像坏了。`External`（allow_external=true）与
`Unmanaged`（false）都算只读，前者来自只读认领，后者只是检测到了未接管的 dsh。
这两种状态都退出即退出，不隐藏、也不停止外部服务。

## 13. 控制面（已落地）

`dsh-tray.exe status --json | open | start | stop | restart | reload | show | hide | quit [--keep-server]`，
通过命名管道 `\\.\pipe\dsh-tray-v1-<hash>` 发 JSON Lines，一问一答。
管道实例常驻复用，不每个请求销毁重建；客户端断开（`ERROR_NO_DATA`）只重置当前连接；
读请求有 5s 超时，一个不说话的客户端不能卡死整个控制面。
ACL 仅当前用户；不提供任意命令执行；`status` 不返回 token。
`hide` 与 `quit --keep-server` 等价：只在 `is_owned()` 时隐藏托盘、进程留在后台；
只读状态下 `hide` 返回错误（提示用 `quit`），`quit` 只退出托盘、不碰外部服务。
`quit` 在自有服务下结束托盘进程并停止服务。
`reload` 与菜单「重载配置」走同一条重读路径，应答里带 `warnings`、`service_restart`、
`tray_restart` 三个字段；CLI 把警告与「何时生效」写到 stderr。

## 14. 配置 `tray.yml`

exe 同目录优先（非空文件），否则 `%APPDATA%\dsh-tray\tray.yml`。
文件不存在时按内置默认值运行；「打开 tray.yml」在缺失时先写一份带注释的示例再打开。

```yaml
dsh:
  command: ""          # 显式 bin.js；空 = 自动发现
  node: ""             # 空 = PATH 上的 node.exe
  profile: web         # 仅支持提供 Web UI 的 profile
  port: 3080
  home: ""             # 空 = dshvm active-data / 继承环境
  args: []             # 额外参数
  auto_start: true
  allow_external: false # 是否接收（只读认领）非托盘启动的 dsh
  start_timeout_ms: 60000
restart:
  on_exit: on_crash    # never | on_crash | always
  window_ms: 8000
ui:
  locale: ""           # 空 = 跟随系统
  open_on_start: true  # 启动服务后自动打开（含从 Starting 就绪的路径）
  mode: browser        # 仅 browser；其它值会 warning
  dark_menu: auto      # auto | always | never
logs:
  max_bytes: 4194304   # 运行中按此大小轮转
  keep: 3
```

实例级状态（令牌缓存、日志）在 `%LOCALAPPDATA%\dsh-tray\<hash>\`，`<hash>` 由实际
`DSH_HOME + profile` 的稳定 FNV-1a 哈希产生；`update.json` 是全局的。
配置文件接受 UTF-8 BOM（记事本保存的 `tray.yml` 不会因此整份失效）。

### 14.1 重载语义

菜单「更多 → 重载配置」与控制面 `reload` 都会重读**同一份**已解析的配置文件（不重新
判断 exe 同目录 / `%APPDATA%` 的优先级），按改动分成三档：

| 档位 | 字段 | 行为 |
|---|---|---|
| 立即生效 | `ui.locale`、`ui.dark_menu`、`update.*`、`restart.*`、`logs.*`、`dsh.allow_external` | 更新内存配置；语言/主题/图标/更新目标/日志轮转/重启策略/外部实例认领立刻跟着变 |
| 下次启动生效 | `dsh.command`、`dsh.node`、`dsh.port`、`dsh.args`、`dsh.start_timeout_ms` | 写入内存；运行中的子进程不动，下次 `start`/`restart` 用新值 |
| 需重启托盘 | `dsh.home`、`dsh.profile` | 不改内存中的这两个值（它们决定互斥名、控制面管道、令牌缓存/日志目录），只提示重启托盘 |

`dsh.auto_start` 与 `ui.open_on_start` 也只在托盘启动时读取，重载不会触发启动或打开。
读取失败（文件被删/权限）时保留当前配置并报错，不退回默认值；解析警告替换「关于」里的
旧列表。重载从不自动重启服务：重启会中断会话，是否重启由用户点「重启服务」决定。

控制面 `reload` 与菜单的差别只在 identity 字段：CLI 启动时按**当前文件**计算管道名，
改了 `dsh.home` / `dsh.profile` 后它会算出新管道、连不上旧托盘；这种情况用菜单重载，
或直接重启托盘。

## 15. 更新渠道（P2）

- `update.channel: latest | next | newest | pinned`，默认 `latest`。
- `newest` 在 `latest` / `next` / `alpha` 三个 dist-tag 里取最高 semver（含 alpha）。
- `update.registry`：npm 源，只接受 `https://`，默认 `https://registry.npmjs.org`；
  国内可换 `https://registry.npmmirror.com`。检查直接打该源的
  `/-/package/@deepseek-ai/dsh/dist-tags`（与 `npm dist-tag ls` 同一端点），不读 `.npmrc`。
- `update.proxy`：`auto`（跟随系统代理，默认）/ `direct` / `http://host:port`；
  WinHTTP 没有 SOCKS 支持，`socks5://` 在解析时告警并回退。
- 24h 缓存 `update.json` 记录来源源，换源后旧缓存作废，避免拿别的源的结果当最新。
- 安装更新时把 `npm_config_registry`（以及具名代理的 `npm_config_proxy` /
  `npm_config_https_proxy`）注入 `dshvm` 子进程，dshvm 内部就是 `npm view` / `npm install`。
- 失败按阶段（会话/连接/请求/发送/响应/状态码/解析）报错，带 Win32 错误码与源、代理策略。
- 应用：`dshvm install <version>` → `dshvm use <version>` → 重启；只升不降，回退走版本菜单。
  安装输出追加到实例日志目录的 `update.log`；`install` 超时 600s、`use` 超时 60s，
  超时会杀掉 dshvm 子进程并报错。
- `pinned` 时不发起检查、不提供安装；安装完成只重启托盘自有的服务，外部实例只提示。
- 托盘不删除 dshvm 版本，也不清理 `~/.dsh-versions`；历史版本删除由用户用 dshvm 完成。

## 16. 技术选型

- Rust 2024，MSRV 1.85，`windows-sys 0.61` + `serde_json` + `winreg`。
- 不引入 tokio、WebView、HTTP 客户端、YAML crate。
- 子进程用 `std::process::Command` + `creation_flags(CREATE_NO_WINDOW)`；
  Job Object、托盘、菜单、GDI 用 windows-sys。
- 图标直接写 32bpp DIB 像素，`CreateIconIndirect`，不做位图缩放。

## 17. 里程碑

| 阶段 | 内容 | 状态 |
|---|---|---|
| P0 | 骨架、单实例、托盘/菜单/图标状态、自启、两种退出、配置解析 | 已落地 |
| P1 | 目标解析、Job、stdout 抓 token、动态端口、外部发现、重启策略 | 已落地 |
| P2 | 版本菜单、更新渠道、控制面 CLI | 已落地 |
| P2 | 桥接管道（原型已落地）、应用窗口 | 进行中 |
| P3 | 会话/用量/通知（经桥接插件） | 待排 |

## 18. 风险

- `dsh web:` 与 `--no-open` 是内部契约，可能变；解析失败时回退“打开裸地址”，
  托盘图标会显示“无登录令牌”。
- 硬杀进程可能中断进行中的工具调用；先实测，必要时补“空闲检测”。
- 同机多 dshvm isolated home：实例 key、令牌缓存、日志目录都按实际 `home + profile` 隔离。
- 外部实例无 token 时只能依赖 30 天 cookie；文档必须写清楚。
- 端口指纹的 401 响应可能被启动中的 503 或 700ms 超时误判；冲突/未接管状态按 pid 变化
  或 30s 退避重试。
- stdout/stderr 管道必须与托盘进程同寿命；「服务继续运行」用隐藏托盘实现，而不是让托盘
  进程退出后把管道留给 dsh。

## 19. 测试

- `settings` 解析：默认值、嵌套、引号、内联列表、注释、BOM、ui.mode warning。
- 配置重载：按字段分档（立即生效 / 下次启动 / 需重启托盘），identity 保持旧值。
- `target`：profile 默认、dshvm 指针、DSH_HOME 覆盖。
- `server`：URL 行解析、脱敏、端口顺延、运行中日志轮转、重启窗口判定。
- `discover`：两种 bin.js 布局、`--profile web` / `--profile=web`、监听地址过滤、401 指纹。
- `token` / `bridge`：DPAPI 绑定、指针/应答校验。
- `paths`：实例级目录不共享。
- `icon`：像素绘制边界（16/32）无越界、Unmanaged 状态。
- 应用层状态迁移（隐藏托盘、open_on_start、token 重试）目前靠手工验证，后续可抽纯状态机测试；
  退出动作表已抽成纯函数 `exit_plan` 并有单测。
