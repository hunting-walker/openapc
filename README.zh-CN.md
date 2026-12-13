[English](README.md) | 简体中文

# OpenAPC

OpenAPC 是面向 Linux 环境的 APC PowerChute Serial Shutdown 代理工作流 Rust 替代实现，提供无需 Java 的本地 UPS 监控、主机关机编排、外部告警通知以及离线 Web 管理界面。

## 声明

OpenAPC 是基于 MIT 许可证发布的独立开源项目（见 [`LICENSE`](LICENSE)）。APC 与 PowerChute 为 Schneider Electric SE 或其关联公司的商标。OpenAPC 与 Schneider Electric 无隶属、背书或赞助关系。

主机关机和 UPS 输出断电会直接影响运行中的主机和负载设备。启用自动关机前，请务必先使用 `--probe` 验证 UPS 识别结果，并在默认演练模式（`[shutdown] execute = false`）下完成配置验证。

---

## 功能现状与实机验证

### 已实现并验证

- **UPS 协议与传输**：
  - Linux USB 标准 HID（`hiddev`，兼容 PowerChute 用法）与 USB MicroLink（`hidraw`）。
  - 串口 MicroLink 自动探测（`9600` / `57600` 波特率），并支持回退至 UPSLink / Smart-UPS（`2400` 波特率）。
  - USB 自动发现与守护进程断线自动重连（启动时若未接入 UPS，将以 `degraded` 健康状态启动 REST API / Web UI 并按轮询周期重试；`--probe` 与 `--once` 仍快速失败）。
  - Linux `/proc` 共享设备占用检测（识别 `upowerd`、`apcupsd` 或重复进程），通过 `--probe` 输出、`device_conflict` 事件、`/api/v1/health` 与控制台横幅告警。
- **关机安全策略与硬件控制**：
  - 默认仅演练主机关机（`[shutdown] execute = false`）。
  - 低电量 / 低运行时间连续两次采样确认机制：市电恢复自动取消，通信中断期间若倒计时到期则继续执行，并支持可选的 PowerChute 兼容 UPS 输出断电（`[ups] turn_off_on_shutdown = true`）。
  - `openapc-upsctl` 命令行工具：查看 HID 用法、读写 PowerChute 设置、电池自检、运行时间校准以及延时断开 UPS 输出。
- **REST API、通知渠道与离线 Web UI**：
  - 本地 Bearer Token 鉴权的 REST API 与 SSE 实时推送（`/api/v1/stream`），支持分级密钥（`read-only`、`write`、`power-off`）、`[web]` 全局安全开关及审计日志。
  - 支持本地 `wall` 终端广播以及异步外部通知：Webhook（14 种预设：飞书、Bark、ntfy、Gotify、企业微信多种格式、钉钉、Discord、Slack、Telegram、通用 JSON）、企业微信自建应用（`[[wecom_apps]]`）、SMTP 邮件（`starttls`/`tls`/`none`）以及带超时控制和进程组清理的命令钩子；敏感配置以 `0600` 权限落盘（`*_file` 密钥路径仅允许本地 TOML 修改）。
  - 离线 Vue 3 + TypeScript + Nuxt UI 控制台，可通过 `--features embedded-ui` 直接嵌入 `openapc-agent` 单文件部署并支持预压缩 gzip 分发，也支持 `[web] static_dir` 或 nginx 反向代理。
  - 提供 Linux 多架构发布产物（`amd64`、`arm64`、`armhf`）`.deb` 与 `.tar.gz`。

### 已验证硬件

- **型号**：`051d:0002` APC Back-UPS `BK650M2_CH`（`/dev/usb/hiddev0`）
- **实机验证项**：
  - 市电断电（`on_battery`）与恢复（`online`）状态检测。
  - 电池供电状态下延时关闭 UPS 输出（`shutdown-after-delay`）。
  - UPS 输出关闭后市电恢复，UPS 自动恢复输出供电（主机是否自动开机取决于主板 BIOS/UEFI 的来电自启 / `AC Restore` 设置）。

---

## 快速开始

### 1. 在 Linux 上安装（Debian / Ubuntu `.deb`）

从 GitHub Releases 下载对应架构（`amd64`、`arm64`、`armhf`）的 `.deb` 包（或运行 `scripts/build-deb.sh` 本地打包）后安装：

```bash
sudo apt install ./openapc_0.1.0_amd64.deb
```

也可以从源码编译并通过 `packaging/install.sh` 安装（交叉编译与源码安装细节见 [packaging/README.md](packaging/README.md)）：

```bash
cd frontend && pnpm install --frozen-lockfile && pnpm run build && cd ..
cargo build --release --bins --features embedded-ui
sudo packaging/install.sh
```

### 2. 运行只读探测（`--probe`）

`--probe` 仅读取一次 UPS 快照后退出，不会启动事件循环、修改 UPS 参数或触发关机：

```bash
sudo openapc-agent --driver usb --probe
```

示例输出：

```text
driver=hiddev-usb
line_state=online
battery_capacity_percent=99
runtime_remaining_secs=1313
load_percent=18
model=Back-UPS BK650M2_CH
serial=8B2637C58194
raw_status=hiddev ac_present=1 discharging=0
```

如果其他进程（例如 Ubuntu 桌面环境中的 `upowerd`）同时占用了该 UPS 设备，`--probe` 会输出 `warning=` 提示。处理方法见 [packaging/README.md](packaging/README.md#shared-ups-device-conflicts-upowerd--desktop-suspend)。

### 3. 启动服务并访问 Web 控制台

```bash
sudo systemctl enable --now openapc-agent
journalctl -u openapc-agent -f
```

使用默认打包配置（[packaging/openapc.toml.example](packaging/openapc.toml.example)）时，`openapc-agent` 会在 `http://127.0.0.1:6547` 同时提供 Web UI 和 `/api/v1/*` 接口，访问所需的初始 Bearer Token 位于 `/etc/openapc/api.token`：

```bash
sudo cat /etc/openapc/api.token
```

---

## 关机安全开关

主机关机**默认为演练模式（dry-run）**。只有在显式传入 `--execute-shutdown` 或配置 `/etc/openapc/openapc.toml` 后才会执行真实关机：

```toml
[shutdown]
execute = true
```

自动关机流程中的 UPS 输出断电是第二道独立开关，并且仅在 `[shutdown] execute = true` 同时成立时才会执行：

```toml
[ups]
turn_off_on_shutdown = true
turn_off_delay_secs = 120
```

请确保 `ups.turn_off_delay_secs` 大于 `shutdown.grace_secs`，且留足操作系统安全停机时间。完整状态机说明见 [docs/configuration.md](docs/configuration.md)。

---

## 文档索引

除 `TODO.md` 外，以下技术参考文档与部署手册正文为英文：

| 文档 | 内容说明 |
| --- | --- |
| [docs/configuration.md](docs/configuration.md) | `openapc.toml` / INI 全字段说明、关机状态机、密钥分级权限及热更新/需重启项区分 |
| [docs/api.md](docs/api.md) | REST API 端点全览、权限矩阵、SSE `/api/v1/stream` 推送格式、`EventKind` 列表与 `curl` 示例 |
| [docs/notifications.md](docs/notifications.md) | `notifications.toml` 配置：Webhook（14 种预设）、企业微信自建应用、SMTP 邮件及命令钩子（`OPENAPC_*` 环境变量） |
| [docs/cli.md](docs/cli.md) | `openapc`、`openapc-agent`、`openapc-upsctl`、`openapc-notify`、`openapc-shutdown` 与实机测试脚本说明 |
| [docs/architecture.md](docs/architecture.md) | 数据流架构图、Rust/前端源码结构、硬件锁、原子持久化及预压缩离线 UI 管线 |
| [packaging/README.md](packaging/README.md) | `.deb` 与交叉编译打包、`install.sh`/`uninstall.sh`、systemd `LoadCredential`、`upowerd` 冲突处理及可选 nginx 反代 |
| [frontend/README.md](frontend/README.md) | Vue 3 前端开发、离线图标打包、代码检查与静态/内嵌托管说明 |
| [docs/powerchute-eventactionscfg.md](docs/powerchute-eventactionscfg.md) | Windows PowerChute 1.3 事件动作页面参考记录 |
| [CHANGELOG.md](CHANGELOG.md) | 版本变更记录 |
| [TODO.md](TODO.md) | 项目任务清单与验证基线（中文） |

---

## 开发与校验

Rust 后端校验：

```bash
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-targets --all-features
```

前端校验（在 `frontend/` 目录下执行）：

```bash
pnpm install --frozen-lockfile
pnpm run lint --max-warnings=0
pnpm run typecheck
pnpm run test
pnpm run build
```

本地构建 `.deb` 包（支持通过 `TARGET=...` 指定 `amd64`、`arm64`、`armhf`）：

```bash
scripts/build-deb.sh
# TARGET=aarch64-unknown-linux-gnu scripts/build-deb.sh
# TARGET=armv7-unknown-linux-gnueabihf scripts/build-deb.sh
```
