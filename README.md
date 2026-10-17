# DSH Tray

一个原生 Windows 托盘，用来托管本机 [DeepSeek Harness](https://github.com/deepseek-ai/deepseek-harness)（`dsh`）的 Web 服务。
对标 [mihomo-tray-rs](https://github.com/maboloshi/mihomo-tray-rs)：单 exe、无控制台、原生 Win32 菜单。

> 非官方项目，与 DeepSeek 无关。

## 状态

| 阶段 | 内容 | 状态 |
|---|---|---|
| P0 | 骨架、单实例、托盘/菜单/状态图标、自启、两种退出、配置解析 | 已落地 |
| P1 | 目标解析、Job、抓 token、动态端口、外部发现、重启策略 | 进行中 |
| P2 | 版本菜单、更新渠道、桥接管道、控制面 CLI、应用窗口 | 待排 |

已实现：读取 `tray.yml`、单实例、托盘图标状态、启动/停止/重启 `dsh`、
从 stdout 抓 `dsh web:` 登录链接、Job Object 归属、开机自启、两种退出语义、中英文界面。

尚未实现：外部实例的 401 指纹确认、dshvm 版本切换与更新检查、桥接插件、控制面 CLI、
DPAPI 令牌缓存、应用窗口模式。详见 [docs/DESIGN.md](docs/DESIGN.md)。

## 构建

```powershell
cargo build --release     # target\release\dsh-tray.exe
cargo test
```

要求 Rust stable（edition 2024，MSRV 1.85）。应用清单（Common-Controls v6、PerMonitorV2 DPI）
由 `build.rs` 用 linker 参数嵌入。

## 配置

`tray.yml`：exe 同目录优先（必须非空），否则 `%APPDATA%\dsh-tray\tray.yml`。
默认值见 [assets/tray_Sample_zh.yml](assets/tray_Sample_zh.yml)。

```yaml
dsh:
  profile: web         # 默认 web；仅支持提供 Web UI 的 profile
  port: 3080           # 占用时自动顺延
  auto_start: true
ui:
  locale: ""           # 空 = 跟随系统
```

`dsh.command` / `dsh.node` / `dsh.home` 留空时自动发现：dshvm 的
`current-bin.txt` / `active-data.txt` → npm 全局 → npx 缓存。

## 文档

- [设计](docs/DESIGN.md)
- [决策记录](docs/DECISIONS.md)
- [参考项目评估](docs/REFERENCES.md)

## 许可

MIT
