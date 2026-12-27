# 决策记录

本文件是实施时的唯一决策来源。改动任何一条，先改这里，再改实现。

| # | 决策 | 理由 / 备注 |
|---|---|---|
| D1 | 形态为 launcher：托盘是 dsh 的父进程 | 只有父进程才能在服务停止后可靠地重新启动它；sidecar 方案（插件拉起托盘）已被证明失效 |
| D2 | 单 exe、原生 Win32、无 WebView、无 .NET / PowerShell | 对标 mihomo-tray-rs；托盘路径里不出现 pwsh |
| D3 | 退出菜单按状态生成：自有服务「隐藏托盘（进程与 Job 保留）」+「退出并停止服务」；外部/未接管「退出（不停止外部服务）」；已停止/失败「退出」 | 默认 Job 带 `KILL_ON_JOB_CLOSE`；隐藏只删图标，不 `DestroyWindow`、不关管道。否则 dsh 下一次写 stdout/stderr 会 EPIPE 退出 |
| D4 | 服务进程放进 Job Object，支持在 Job 内收养自重启接替者 | 强杀托盘也不留孤儿 node；重启窗口内 Job 句柄保持打开，窗口结束仍无接替者才 Terminate |
| D5 | 进程指纹 = `bin.js` + 配置的 profile，不按 `dsh` 模糊匹配 | 避免误杀 `dsh-plugin-*`、编辑器、构建工具 |
| D6 | 端口由托盘选，显式传 `--port`，占用顺延 | dshvm 会静默改口（3080→3081），写死端口必坏 |
| D7 | 令牌只从三条路拿：stdout / DPAPI 缓存 / 桥接插件 | 不支持固定 token；伪造 cookie 属绕过鉴权，不做 |
| D8 | 桥接插件用“命名管道 + 无 token 指针文件”，token 靠 `webserver/entry-url` emit 取得 | token 不落盘；`connection.authenticatedUrl` 不是服务，插件只能用 emit（D8 于 2026-11-28 按源码复核修正）；管道用 Node 默认 DACL（owner/SYSTEM/Admins） |
| D9 | 外部实例只读认领，不默认接管退出 | 无 token 时只能依赖 30 天 cookie；要登录需先手动停止该实例，再由托盘启动 |
| D10 | `restart.on_exit` 默认 `on_crash` | 托盘自己发起的停止/重启不触发自动拉起 |
| D11 | 自重启窗口 8s，发现新后端就在原 Job 里收养，不额外拉起 | 窗口结束仍无接替者时清掉 Job 里遗留进程，避免孤儿 |
| D12 | 应用窗口（Edge/Chrome `--app`）放 P2 | v1 默认浏览器；任务栏身份还需一整套 COM，收益低 |
| D13 | 托盘图标即状态：外圈状态 + 中心点 token | 每 DPI 现画；token 变化立即刷新，uptime 每分钟刷新 tooltip；Explorer 重启后重注册 |
| D14 | 更新渠道 `latest` 默认，支持 `next` / `newest` / `pinned` | `newest` 纳入 alpha 线，取最高 semver；只升不降 |
| D15 | dsh 更新交给 dshvm：`install` → `use` → 重启 | `install` 不会自动切换；旧 slot 保留用于回退 |
| D16 | profile 可配置，默认 `web`；仅支持 web-capable profile | 实例隔离按 `DSH_HOME + profile` |
| D17 | 控制面只做本地命名管道 + CLI JSON | 不做本地 HTTP；不提供任意命令执行；status 不返回 token |
| D18 | 不做会话列表 / 用量 / 通知（v1） | 会话是 zstd JSONL；需要时经桥接插件走稳定契约 |
| D19 | 单实例互斥名带 `home + profile` 哈希；令牌缓存/日志/控制面用同一 key | 允许隔离环境各一个托盘，且实例级状态文件不共享 |
| D20 | 配置 `tray.yml`，exe 同目录优先，否则 `%APPDATA%\dsh-tray` | 便携；沿用 mihomo-tray 的极简 YAML 子集 |
| D21 | 界面中英双语，跟随系统，可配置 | 菜单/提示/日志头；代码注释英文 |
| D22 | 不请求管理员权限 | 与 dsh 同权限；提权只会放大 token 风险 |
| D23 | 默认不接管外部 dsh：`dsh.allow_external` 默认 `false` | 关闭时状态为 `Unmanaged`（不是 Failed），不后台轮询桥接，但「打开 Web UI」仍可用（点击时桥接 → 令牌缓存 → 裸地址），不能启停 |
| D24 | “隐藏托盘（服务继续运行）”只 `NIM_DELETE`，进程留在后台持有 Job 与管道 | 旧方案“退出进程 + 交接记录”会让 dsh 在下次写日志时 EPIPE；再次启动 exe 通过控制面 `show` 把图标显示回来 |
| D25 | 实例 key 用固定 FNV-1a 计算实际 `home + profile` | `DefaultHasher` 不保证跨 Rust 版本稳定；key 要跨升级保持一致 |
| D26 | 周期性的端口探测和桥接 token 重试移到后台线程，结果用 `WM_APP` 回投 | 3s 轮询/10s token 重试不再冻结托盘；用户主动 Open/Start 仍做一次性同步探测，`dshvm use` 仍在 UI 线程（后续继续异步化） |
| D27 | 日志在运行中按 `logs.max_bytes`/`logs.keep` 轮转 | 只在启动时检查会让长跑服务日志无限增长 |
| D28 | 隐藏托盘只用于托管自有服务；只读状态（`External`/`Unmanaged`）下退出即退出，且退出路径不调用 `Server::stop()` | “隐藏”的唯一理由是保住 Job 与 stdout 管道（D3/D24），只读状态两者都不存在；让图标消失但进程留下只会得到一个永久失联的进程 |
| D29 | 「重载配置」重读同一个 `tray.yml`：UI/更新/日志/重启策略/`allow_external` 立即生效，启动参数下次启动生效，`home`/`profile` 需重启托盘 | 重载不自动重启服务，避免中断会话；identity 字段运行中不可换（互斥名/管道/缓存目录都已按旧值建好） |
| D30 | 托盘 UI 线程在创建第一个窗口前调用 `ImmDisableIME` | 托盘没有文本输入；不禁用 IME 时，第一次聚焦/弹窗会把 Sogou/TSF 等输入法栈注入进程（实测多 8 个模块、约 3–4 MB 私有工作集，注入完整时约 14 MB 共享）；DeskPins 用同一调用把约 40 MB 文本输入栈挡在进程外 |
| D31 | 托盘进程设为 `MEMORY_PRIORITY_LOW`；隐藏托盘时调用 `SetProcessWorkingSetSize(-1,-1)` 修剪工作集 | 托盘是后台进程，内存压力下应优先让出物理页；隐藏后只剩 Job 与管道，实测工作集 11.8 MB → 0.8 MB（提交不变）。消息窗口加 `WS_EX_TOOLWINDOW`，不参与任务栏/Alt+Tab |
| D32 | 桥接兼容性由手动触发的 CI 验证：订阅上游发布邮件后手动运行 `bridge-follow`（`workflow_dispatch` 填版本号）→ Windows runner（单测 + 真 `dsh web` 冒烟）→ 通过则经 GitHub API 提交已验证版本（`bridge/verified-dsh.json`）并在需要时放宽范围，失败开 issue | npm hooks 服务已于 2024-07 停用（API 返回 410 Gone，npm 11+ 移除 `npm hook` 命令）；不常驻轮询，由人按发布通知触发即可；已验证版本集合避免重复重测；API 提交由 GitHub 签名，不在 CI 存 GPG key |

## 待办（尚未决策）

- 停止策略是否需要“先等空闲再停”：先按硬杀实现，实测丢数据后再改。
- 桥接插件是否随托盘分发包一起提供安装入口：先做本地原型（`dsh plugin --profile web add <repo>\bridge`），
  验证拿得到 token 之后再定分发形态；托盘代码不写 profile。
- 应用窗口是否要做任务栏独立图标：P2 定。
