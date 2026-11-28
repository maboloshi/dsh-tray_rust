# DSH Tray

一个原生 Windows 托盘，用来托管本机 [DeepSeek Harness](https://github.com/deepseek-ai/deepseek-harness)（`dsh`）的 Web 服务。
对标 [mihomo-tray-rs](https://github.com/maboloshi/mihomo-tray-rs)：单 exe、无控制台、原生 Win32 菜单。

> 非官方项目，与 DeepSeek 无关。

## 状态

| 阶段 | 内容 | 状态 |
|---|---|---|
| P0 | 骨架、单实例、托盘/菜单/状态图标、自启、两种退出、配置解析 | 已落地 |
| P1 | 目标解析、Job、抓 token、动态端口、外部发现、重启策略 | 已落地 |
| P2 | 版本菜单、更新渠道、控制面 CLI、桥接插件（原型） | 进行中 |
| P2 | 应用窗口 | 待排 |

已实现：读取 `tray.yml`、单实例、托盘图标状态、启动/停止/重启 `dsh`、
从 stdout 抓 `dsh web:` 登录链接、Job Object 归属、开机自启、两种退出语义、中英文界面、
外部实例指纹确认与日志监管、DPAPI 令牌缓存、dshvm 版本菜单与更新检查、控制面 CLI、
桥接插件原型（外部/被收养实例也能拿到登录链接）。

尚未实现：应用窗口模式；桥接插件的分发与自动安装（当前要手动 `dsh plugin` 装）。
详见 [docs/DESIGN.md](docs/DESIGN.md)。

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
菜单「更多 → 打开 tray.yml」在文件不存在时会先写一份带注释的默认配置再打开；
`.yml` 没有真实关联（只挂着系统的「选取应用」）时用记事本打开。

```yaml
dsh:
  profile: web         # 默认 web；仅支持提供 Web UI 的 profile
  port: 3080           # 占用时自动顺延
  auto_start: true
  allow_external: false
ui:
  locale: ""           # 空 = 跟随系统
```

`dsh.allow_external` 默认 `false`：托盘只托管自己启动的 dsh。端口上已有别人启动的 dsh
时不接管（按端口冲突提示，不后台轮询桥接），但「打开 Web UI」仍然可用——点击时先问桥接插件、
再回退令牌缓存，都拿不到就打开裸地址，只是不能对它做启停/重启。
例外是「仅退出托盘（服务继续运行）」留下的那个服务：托盘会写一份不含令牌的
`pid + 启动时间 + 端口` 记录，下次启动把它**收回托盘管理**（重新放进 Job，可停止/重启；
token 走桥接/缓存），记录读取即删除。

`dsh.command` / `dsh.node` / `dsh.home` 留空时自动发现：dshvm 的
`current-bin.txt` / `active-data.txt` → npm 全局 → npx 缓存。

## 控制面

托盘在跑时可以直接从命令行驱动，不必点菜单：

```powershell
dsh-tray.exe status          # state=… port=… version=… token=…
dsh-tray.exe status --json
dsh-tray.exe open | start | stop | restart
dsh-tray.exe quit [--keep-server]
```

走本机命名管道 `\\.\pipe\dsh-tray-v1-<hash>`（`<hash>` 由 DSH home + profile 决定），
ACL 仅当前用户，一问一答 JSON Lines，`status` 不返回 token。
托盘没在跑时打印一行错误并返回退出码 2。

## 桥接插件（原型）

不是托盘启动的 dsh 不会把 token 交给任何人。装一个宿主插件就能补上：

```powershell
dsh plugin --profile web add <本仓库的 bridge 目录>
```

也可以用插件管理里 **Plugins → Add plugin** 指向同一个目录；包里带了
`locale/{en,zh}.json`、`icon.svg`、`docs/DETAIL.md`，卡片能正常显示标题/描述/详情/图标。
市场条目形态用 `github:<owner>/<repo>#path:/bridge`（市场支持 monorepo 子目录包）。

插件在服务进程内按官方路径 `webserver/entry-url` 取当前登录链接，写一份不含 token 的指针
`%USERPROFILE%\dsh-tray\<pid>.json`，再用命名管道 `\\.\pipe\dsh-tray-bridge-v1-<pid>`
回答 `{"v":1,"cmd":"session"}`。托盘发现外部实例时先问桥接，再回退 DPAPI 缓存；
两者都拿不到就只给裸地址（靠 30 天 cookie）。契约见 [bridge/README.md](bridge/README.md)。

## 文档

- [设计](docs/DESIGN.md)
- [决策记录](docs/DECISIONS.md)
- [参考项目评估](docs/REFERENCES.md)

## 许可

MIT
