# 参考项目评估

评估时间：2026-10。结论用于实施时“借什么 / 避什么”，避免重新翻旧账。

| 项目 | 形态 | 借什么 | 避什么 |
|---|---|---|---|
| [fancr-code/dsh-tray-launcher](https://github.com/fancr-code/dsh-tray-launcher) | PowerShell + VBS + npm 包 | 从 stdout/日志正则抓 `dsh web: <url>`；端口就绪后再打开一次；dsh 自动定位顺序（PATH → npx 缓存 → npm 全局） | 写死 3080；停止时按“命令行含 dsh”扫杀（会误伤）；`Get-HarnessUrl` 缓存不随重启失效（旧 token）；启动不传 `--no-open` 导致双开 |
| [ChenSiyun1234/dsh-tray-windows](https://github.com/ChenSiyun1234/dsh-tray-windows) | 单文件 C# + csc | Job Object `KILL_ON_JOB_CLOSE` + 收养旧后端；`bin.js` + `web/--profile web` 精确指纹；Edge `--app` + 私有 profile；多尺寸图标；日志 4MB 轮转 | 只开裸 URL（无 token，cookie 过期即 401）；`DshBin` 硬编码 `%APPDATA%\npm`（dshvm 下找不到）；每分钟杀所有其它 `dsh web`（会误杀 isolated 实例）；UI 线程阻塞 |
| [GZMULDY/dsh-windows-tray](https://github.com/GZMULDY/dsh-windows-tray) | dsh 插件 + 内置 PowerShell 托盘（sidecar） | `ctx.provide('tray', …)` 暴露控制能力的思路 | 插件随服务死，停止后无法可靠再启动；启动命令用 `--import tsx/esm <argv[1]>`（正常安装必失败）；写死 3080；裸 URL；按端口占用者杀进程；默认路径是作者机器 |
| [nxz1026/dsh-tray](https://github.com/nxz1026/dsh-tray) | PowerShell + WinForms | 远程/SSH 模式的产品思路（v1 不做）；菜单项命名参考 | 写死 3080；无 token；依赖 PowerShell 运行时 |
| [SpookySandwich/deepseek-harness-windows](https://github.com/SpookySandwich/deepseek-harness-windows) | Tauri 2 + sidecar（已归档） | 托盘/通知/安装器的产品化思路 | 自带 runtime、体积大；与用户已有 CLI/dshvm 工作流脱节 |
| 官方桌面端 | Electron/Tauri 壳 | 说明“完整客户端”不是本工具的竞争面 | 不托管用户已有 CLI 服务与 dshvm 版本 |

## 关键结论

1. 没有任何一款同时具备：原生 Rust 单 exe + dshvm 集成 + 动态端口 + token 获取 + Job 归属。
2. 令牌抓取路线已被 fancr 生产验证；进程归属路线已被 ChenSiyun 验证；两者需要合并。
3. 所有现存工具都写死 3080，在 dshvm 顺延端口的机器上都会误判。
4. “插件拉起托盘”的 sidecar 模型无法承担“启动已停止的服务”，不要采用。

## 可复用的代码骨架

`D:\App\github项目\mihomo-tray_rust` 中与业务无关的部分可直接借鉴：

- `src/win/mod.rs`：隐藏窗口、`NOTIFYICON_VERSION_4`、`TaskbarCreated`、暗色菜单、消息循环；
- `src/win/menu.rs`：菜单构建与命令分发；
- `src/icon.rs`：按 DPI 绘制图标、`CreateIconIndirect`；
- `src/instance.rs`：命名互斥；
- `src/win/autostart.rs`：HKCU Run；
- `src/settings.rs`：极简 YAML 子集解析；
- `build.rs` + `app.manifest`：manifest 嵌入（Common-Controls v6 / PerMonitorV2 DPI）。
