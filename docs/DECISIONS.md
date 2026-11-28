# 决策记录

本文件是实施时的唯一决策来源。改动任何一条，先改这里，再改实现。

| # | 决策 | 理由 / 备注 |
|---|---|---|
| D1 | 形态为 launcher：托盘是 dsh 的父进程 | 只有父进程才能在服务停止后可靠地重新启动它；sidecar 方案（插件拉起托盘）已被证明失效 |
| D2 | 单 exe、原生 Win32、无 WebView、无 .NET / PowerShell | 对标 mihomo-tray-rs；托盘路径里不出现 pwsh |
| D3 | 两种退出：仅退出托盘 / 退出并停止服务 | 默认 Job 带 `KILL_ON_JOB_CLOSE`；“仅退出”先清标志再关句柄 |
| D4 | 服务进程放进 Job Object，支持收养旧后端 | 强杀托盘也不留孤儿 node；收养用 `AssignProcessToJobObject` |
| D5 | 进程指纹 = `bin.js` + 配置的 profile，不按 `dsh` 模糊匹配 | 避免误杀 `dsh-plugin-*`、编辑器、构建工具 |
| D6 | 端口由托盘选，显式传 `--port`，占用顺延 | dshvm 会静默改口（3080→3081），写死端口必坏 |
| D7 | 令牌只从三条路拿：stdout / DPAPI 缓存 / 桥接插件 | 不支持固定 token；伪造 cookie 属绕过鉴权，不做 |
| D8 | 桥接插件用“命名管道 + 无 token 指针文件”，token 靠 `webserver/entry-url` emit 取得 | token 不落盘；`connection.authenticatedUrl` 不是服务，插件只能用 emit（D8 于 2026-11-28 按源码复核修正）；管道用 Node 默认 DACL（owner/SYSTEM/Admins） |
| D9 | 外部实例只读认领，不默认接管退出 | 无 token 时只能依赖 30 天 cookie；要登录就“接管并重启” |
| D10 | `restart.on_exit` 默认 `on_crash` | 托盘自己发起的停止/重启不触发自动拉起 |
| D11 | 自重启窗口 8s，发现新后端就收养，不额外拉起 | 插件 spawn 新进程后旧进程退出时避免起第三个 |
| D12 | 应用窗口（Edge/Chrome `--app`）放 P2 | v1 默认浏览器；任务栏身份还需一整套 COM，收益低 |
| D13 | 托盘图标即状态：外圈状态 + 中心点 token | 每 DPI 现画，不做位图缩放；Explorer 重启后重注册 |
| D14 | 更新渠道 `latest` 默认，支持 `next` / `newest` / `pinned` | `newest` 纳入 alpha 线，取最高 semver；只升不降 |
| D15 | dsh 更新交给 dshvm：`install` → `use` → 重启 | `install` 不会自动切换；旧 slot 保留用于回退 |
| D16 | profile 可配置，默认 `web`；仅支持 web-capable profile | 实例隔离按 `DSH_HOME + profile` |
| D17 | 控制面只做本地命名管道 + CLI JSON | 不做本地 HTTP；不提供任意命令执行；status 不返回 token |
| D18 | 不做会话列表 / 用量 / 通知（v1） | 会话是 zstd JSONL；需要时经桥接插件走稳定契约 |
| D19 | 单实例互斥名带 `home + profile` 哈希 | 允许多套隔离环境各一个托盘 |
| D20 | 配置 `tray.yml`，exe 同目录优先，否则 `%APPDATA%\dsh-tray` | 便携；沿用 mihomo-tray 的极简 YAML 子集 |
| D21 | 界面中英双语，跟随系统，可配置 | 菜单/提示/日志头；代码注释英文 |
| D22 | 不请求管理员权限 | 与 dsh 同权限；提权只会放大 token 风险 |
| D23 | 默认不接管外部 dsh：`dsh.allow_external` 默认 `false` | 托盘只托管自己启动的实例；关闭时按端口冲突处理、不后台轮询桥接，但「打开 Web UI」仍可用（点击时桥接 → 令牌缓存 → 裸地址），不能启停 |
| D24 | “仅退出托盘”留下的服务用不含令牌的 `pid + 启动时间 + 端口` 记录重新接管 | 那是托盘自己启动的实例，重新放进新 Job 后停止/重启恢复可用，不受 `dsh.allow_external` 限制；记录读取即删除，不构成长期授权 |

## 待办（尚未决策）

- 停止策略是否需要“先等空闲再停”：先按硬杀实现，实测丢数据后再改。
- 桥接插件是否随托盘分发包一起提供安装入口：先做本地原型（`dsh plugin --profile web add <repo>\bridge`），
  验证拿得到 token 之后再定分发形态；托盘代码不写 profile。
- 应用窗口是否要做任务栏独立图标：P2 定。
