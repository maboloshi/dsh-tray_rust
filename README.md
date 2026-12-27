# DSH Tray

一个原生 Windows 托盘，用来托管本机 [DeepSeek Harness](https://github.com/deepseek-ai/deepseek-harness)（`dsh`）的 Web 服务。
单 exe、无控制台、Win32 原生菜单，形态对标 [mihomo-tray-rs](https://github.com/maboloshi/mihomo-tray-rs)。

> 非官方项目，与 DeepSeek 无关。架构、状态机和内部契约见 [设计文档](docs/DESIGN.md)。

## 能做什么

- 启动、停止、重启 `dsh`；托盘图标显示服务状态，退出时按需要停止服务，不留孤儿 node 进程。
- 左键托盘图标直接打开**带登录令牌**的 Web UI；服务没跑时会先启动。
- 端口被占用时自动顺延；已有外部 dsh 时只读发现，不误杀。
- 跟随 dshvm 切换已安装版本、检查并安装更新（dshvm 需自备）。
- 开机自启、配置热重载、中英文界面，以及可选的命令行控制面。

暂未支持：应用窗口模式、会话列表/用量/通知、桥接插件的自动分发；dshvm 的版本删除/清理也不在托盘职责内。

## 快速开始

### 你需要

- Windows 10 / 11。
- Node.js（PATH 上可用，或在 `tray.yml` 里指定 `dsh.node`）。
- 已经装好 `dsh`：推荐 dshvm（`@dsh-so/dshvm`）；npm 全局或 npx 安装也可以，
  或用 `dsh.command` 显式指定 `bin.js`。
- dshvm 只在版本菜单和更新检查时需要，不是启动服务的必要条件。
- 从源码构建还需要 Rust stable + MSVC 工具链（见「从源码构建」）。

### 获取

从 [GitHub Releases](https://github.com/maboloshi/dsh-tray_rust/releases) 下载
`dsh-tray-vX.Y.Z-win-x64.zip`，解压后把 `dsh-tray.exe` 放到任意可写目录，双击运行；
不需要管理员权限。压缩包里的 `tray.yml` 是示例配置，可以照它修改，也可以直接删掉改用内置默认值。

当前版本仍标记为预发布（Pre-release），仍在收集反馈；遇到问题请到
[Issues](https://github.com/maboloshi/dsh-tray_rust/issues) 反馈。每个版本都附带
`SHA256SUMS.txt`，可用 `Get-FileHash .\dsh-tray-vX.Y.Z-win-x64.zip -Algorithm SHA256` 校验。

也可以从源码构建：

```powershell
cargo build --release
# 产物：target\release\dsh-tray.exe
```

从源码构建的 exe 同样可以直接运行，配置文件位置见下方「配置」。

### 第一次运行

- 没有 `tray.yml` 也能运行，默认值内置：profile `web`、端口 `3080`、
  `dsh.auto_start: true`、`ui.open_on_start: true`。
- 托盘图标出现后会**自动启动 dsh**；服务就绪后**自动打开浏览器**。
- **左键**图标 = 打开 Web UI；**右键** = 菜单。
- 默认端口被占用会自动顺延。找不到 dsh 或启动失败时图标变红，右键菜单第一行给出原因。
- 再次运行 exe 不会开第二个托盘；如果图标被隐藏，它会重新出现。
- 想先不自动启动、不自动开浏览器：菜单「更多 → 打开 tray.yml」会在文件不存在时写一份默认配置，
  把 `dsh.auto_start` / `ui.open_on_start` 改成 `false`，再「重载配置」或重启托盘。

### 退出

右键 → 退出：

- 托盘托管着自己的服务时：**隐藏托盘（服务继续运行）** 或 **退出并停止服务**。
  隐藏后再次运行 exe 可恢复图标。
- 外部实例：只有 **退出（不停止外部服务）**。
- 已停止 / 启动失败：只有 **退出**。

## 日常使用

右键菜单（按当前状态增删）：

```text
DSH · 运行中 · web · 0.2.3-alpha.3 · :3080
打开 Web UI
────────
启动服务 / 停止服务 / 重启服务
查看日志 ▶  打开日志 / 打开日志目录
────────
开机自启 ✓
更多 ▶  重载配置 / 打开 tray.yml / 打开 DSH 配置目录
        DSH 版本 ▶ 已安装版本 / 检查更新 / 安装更新
        关于
退出 ▶  隐藏托盘（服务继续运行） / 退出并停止服务
```

- 左键图标直接打开 Web UI；右键打开这个菜单。
- 外部实例（「外部实例（未接管）」/「外部实例（只读）」）下，启动/停止/重启三项置灰，菜单里会写明原因；
  「打开 Web UI」仍然可用。
- 「查看日志 → 打开日志目录」是排查问题的第一站。
- 「关于」显示版本、实际使用的 `tray.yml` 路径和配置警告；启动失败时还附最近几行输出。
- 「开机自启」写当前用户的 `HKCU\...\Run`，不请求提权。

## 配置

`tray.yml`：exe 同目录优先（必须非空），否则 `%APPDATA%\dsh-tray\tray.yml`。
没有文件时使用内置默认值；「更多 → 打开 tray.yml」会先写一份带注释的默认配置。

常见改动（完整默认值见 [assets/tray_Sample_zh.yml](assets/tray_Sample_zh.yml)）：

```yaml
dsh:
  profile: web         # 默认且当前只验证提供 Web UI 的 web profile
  port: 3080           # 占用时自动顺延
  auto_start: true
  allow_external: false # true = 只读认领外部 dsh；false = 只显示「未接管」
ui:
  locale: ""           # 空 = 跟随系统；zh / en
  open_on_start: true
update:
  channel: latest      # latest | next | newest | pinned
  registry: https://registry.npmjs.org   # 只接受 https；国内可换 https://registry.npmmirror.com
  proxy: auto          # auto | direct | http://127.0.0.1:7890
```

改完不必重启托盘：菜单「更多 → 重载配置」或 `dsh-tray.exe reload` 会重读同一份文件。

- 立即生效：`ui.*`、`update.*`、`restart.*`、`logs.*`、`dsh.allow_external`。
- 下次启动或重启服务生效：`dsh.command`、`dsh.node`、`dsh.port`、`dsh.args`、`dsh.start_timeout_ms`。
- 需要重启托盘：`dsh.home`、`dsh.profile`（它们决定单实例名、控制面管道和缓存目录）。

重载读取失败会保留当前配置；解析警告写进「关于」。`dsh.command` / `dsh.node` / `dsh.home`
留空时自动发现 dsh，优先级见设计文档的「目标解析」。

## 版本与更新

托盘不附带、不安装 dshvm；版本菜单和更新检查只在本机已装好 dshvm 时可用。

- **切换版本**：「更多 → DSH 版本 → 版本名」执行 `dshvm use`。托盘自己托管的服务会重启并
  切到新版本；外部实例只提示、不重启，新版本在它下次启动时生效。
- **检查 / 安装更新**：「检查更新」查询 `update.registry` 的 npm dist-tags（缓存 24 小时）；
  「安装更新」执行 `dshvm install` → `dshvm use`，自有服务随后重启，外部实例只提示。日志在
  「查看日志 → 打开日志目录」里的 `update.log`。
- **渠道**：`latest` / `next` / `newest`（含 alpha，取最高版本）/ `pinned`（关闭检查与安装）。
- **只升不降**：只有比当前版本更新的候选才会出现。降级请先用 dshvm 装好旧版本，
  再在版本菜单里切过去。

限制：

- **不支持删除、清理历史版本。** 旧版本会一直占用 `%USERPROFILE%\.dsh-versions`
  （或 `DSHVM_HOME`）；
  要清理请自行运行 dshvm 的删除命令，不要在注册表仍登记时手删目录。
- 删掉的如果是当前版本，托盘会启动失败；先用 `dshvm use` 切到别的版本。
- 只执行 `dshvm use` / `dshvm install`；dshvm 自身的安装、升级、诊断请在终端完成。
- 用 npm 全局或 npx 安装的 dsh 仍可托管，但版本菜单和更新要求检测到 dshvm。
- 显式 `dsh.command` 优先于 dshvm 指针；想跟随版本菜单，请清空 `dsh.command`。
- `dshvm use` 在托盘界面线程同步执行，dshvm 较慢时菜单会短暂卡顿。

dshvm 的发现规则、状态文件和更新实现见设计文档。

## 排障

| 现象 | 怎么办 |
|---|---|
| 双击 exe 没反应 | 可能已经有一个托盘：再运行一次 exe 会显示被隐藏的图标；用 `dsh-tray.exe status` 确认。Explorer 重启后图标会自动恢复。 |
| 图标变红 / 启动失败 | 右键看第一行原因；「查看日志」。常见原因：找不到 `bin.js`（装 dsh/dshvm，或配置 `dsh.command`）、端口被其它程序占用、启动超时。 |
| 显示「外部实例（未接管）」 | 端口上已有不是托盘启动的 dsh。可直接「打开 Web UI」；想托管就先停掉它，再让托盘启动。`allow_external: true` 只是只读认领，仍不能启停。 |
| 打开后 401 / 无登录令牌 | 外部实例拿不到 token：装桥接插件，或停掉它由托盘启动。cookie 默认 30 天，过期后需要重新取。 |
| 「未检测到 dshvm」 | 安装 dshvm 后才能用版本菜单和更新；没有它仍可正常托管 dsh。 |
| 检查 / 安装更新失败 | 打开日志目录看 `update.log`；检查 `update.registry` 与 `update.proxy`，国内可换镜像。 |
| 托盘图标不见了 | 再次运行 exe；或执行 `dsh-tray.exe show`。 |
| 启动一直超时 | 默认 60 秒；看日志，必要时调大 `dsh.start_timeout_ms`。 |

## 卸载与清理

1. 右键 → 退出 → 「退出并停止服务」。
2. 关掉「开机自启」。
3. 删除 exe；如果是便携配置，连同 exe 同目录的 `tray.yml` 一起删。
4. 可选清理：
   - `%APPDATA%\dsh-tray\`：`tray.yml`。
   - `%LOCALAPPDATA%\dsh-tray\`：令牌缓存、日志、更新缓存、崩溃日志。
   - `%USERPROFILE%\dsh-tray\`：桥接插件写的指针文件。
   - 装过桥接插件的，在 dsh 的插件管理里移除。
5. dsh 与 dshvm 本体、`%USERPROFILE%\.dsh-versions` 不受影响，按各自方式处理。

## 从源码构建

要求 Rust stable（edition 2024，MSRV 1.85）和 MSVC 工具链：

```powershell
cargo build --release     # target\release\dsh-tray.exe
cargo test
```

应用清单（Common-Controls v6、PerMonitorV2 DPI）由 `build.rs` 用 linker 参数嵌入。

## 控制面（进阶）

托盘运行时可以从终端驱动，不必点菜单。在 exe 所在目录执行（或写完整路径）：

```powershell
dsh-tray.exe status          # state=… port=… version=… token=…
dsh-tray.exe status --json
dsh-tray.exe open | start | stop | restart | reload
dsh-tray.exe show | hide
dsh-tray.exe quit [--keep-server]
```

- `hide` 等价于 `quit --keep-server`：只在托盘托管自有服务时可用，移除图标、进程留在后台。
- 外部实例下 `hide` 报错；`quit` 只退出托盘，不动外部服务。
- 托盘没在跑时打印一行错误并返回退出码 2。
- 命名管道只允许当前用户，`status` 不返回 token；这是 GUI 程序，需要从终端启动才能看到输出。

## 桥接插件（原型）

不是托盘启动的 dsh 不会主动交出登录令牌。装一个宿主插件后，托盘就能从外部实例拿到带 token 的地址：

```powershell
git clone https://github.com/maboloshi/dsh-tray_rust
dsh plugin --profile web add .\dsh-tray_rust\bridge
```

也可以在插件管理里 **Plugins → Add plugin** 指向同一个目录；市场条目形态：

```text
github:maboloshi/dsh-tray_rust#path:/bridge
```

插件只读、只回答当前会话的登录链接，不联网、不落盘 token；协议见 [bridge/README.md](bridge/README.md)。
<!-- bridge-compat:start -->
桥接插件的 `engines.dsh` 当前接受 `>=0.2.0-rc.1 <0.4.0-0`；新增 dsh 版本时在 GitHub Actions
手动运行 `bridge-follow` 并填入版本号即可验证，通过才提交已验证状态。
<!-- bridge-compat:end -->
托盘发现外部实例时先问桥接、再回退令牌缓存，都拿不到就打开裸地址。

## 安全与隐私

- 登录 token 由 dsh 进程生成；托盘自己启动的服务把 token 放内存 + Windows DPAPI 缓存，
  外部实例的 token 不写缓存。日志会脱敏。
- 不请求管理员权限，不接管外部 dsh 的启停。
- 没有遥测；联网只发生在「检查更新 / 安装更新」，目标是你配置的 `update.registry`。

## 文档

- [设计](docs/DESIGN.md)
- [决策记录](docs/DECISIONS.md)
- [参考项目评估](docs/REFERENCES.md)

## 许可

MIT
