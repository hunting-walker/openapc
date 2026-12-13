# OpenAPC TODO

本清单最初基于 2026-07-12 的项目检查结果，并在 v0.1.0 发布准备期间完成了 P0 与核心可靠性/前端/工程化项（原则：先解决安全、并发与长期运行稳定性问题，再拓展新功能）。

## P0：发布基础

- [x] 明确项目许可证
  - 在仓库根目录添加正式的 `LICENSE`（MIT）。
  - 在 `Cargo.toml` 中声明许可证（`license = "MIT"`）及包元数据。
  - 统一 `README.md`、`packaging/README.md`、`frontend/README.md` 与 Debian 包多段 `copyright` 信息，移除临时下载限制声明。

- [x] 建立持续集成
  - Rust：`cargo fmt --check`、`cargo clippy --all-targets --all-features -- -D warnings`、`cargo test --all-targets --all-features`。
  - 前端：锁文件安装、`lint --max-warnings=0`、`typecheck`、`test`、`build` 及离线产物校验。
  - Shell 与打包：安装、卸载、打包、测试脚本语法检查，以及 Debian `.deb` 构建与内容检查。

- [x] 修复严格 Clippy 检查
  - 完成标准：`cargo clippy --all-targets --all-features -- -D warnings` 以 0 警告通过。

- [x] 清理前端 lint 警告
  - 清理 63 个 Vue 模板格式警告并修复 6 个 `vue-tsc` 类型错误。
  - 完成标准：`eslint src --max-warnings=0` 与 `vue-tsc` 均 0 错误、0 警告。

## P1：安全与可靠性

- [x] 让 Web 权限符合“只读”预期
  - `web.allow_writes = false` 时禁止事件删除等持久化修改。
  - 明确区分事件管理、配置修改、诊断命令和 UPS 断电权限。
  - 为每类端点补充允许/拒绝测试。

- [x] 实现配置文件原子写入
  - 使用同目录临时文件、flush、`sync_all` 和原子 rename。
  - 写入前验证新配置可以重新解析。
  - 保留一个最近可用备份，并测试写入失败场景。

- [x] 控制事件日志增长
  - 增加大小或条数上限以及安全压缩/轮转。
  - 启动时避免无上限扫描历史日志。
  - 测试大日志、损坏行和轮转恢复。

- [x] 持久化事件已读状态
  - 服务重启后保留已读/未读状态。
  - 保证日志轮转和事件删除时同步清理状态。

- [x] 改进健康检查
  - 区分 `starting`、`healthy`、`degraded` 和 `stale`。
  - 返回最后成功采样时间、当前驱动和通信状态。
  - 为无快照、通信中断和恢复补测试。

- [x] 增加前端测试
  - 优先覆盖登录失败、401 自动断开、轮询恢复、事件操作和危险操作确认。
  - 增加一条使用 mock API 的核心端到端流程。

- [x] 拆分过大的模块
  - 优先拆分 `src/api.rs`、`src/agent.rs` 和 `frontend/src/composables/useOpenApc.ts`。
  - 仅在有测试保护时渐进进行，避免一次性重写。
  - [x] 抽取后端通用原子持久化模块。
  - [x] 整理代理轮询的阈值和事件上下文。
  - [x] 抽取前端 UPS 状态、事件和格式化工具。
  - [x] 拆分 API 鉴权、健康检查和事件路由。
  - [x] 拆分代理共享状态、遥测历史和能耗累计。
  - [x] 拆分前端连接、事件和 UPS 控制 composable。
  - [x] 拆分 API 配置/UPS 路由、代理运行/关机策略和前端设置域。

## P2：可观测性与运维

- [x] 为配置修改、诊断和电源操作增加审计日志。
- [ ] 提供诊断包导出：版本、脱敏配置、能力信息、近期事件和健康状态。
- [ ] 提供 Prometheus 指标端点。
- [x] 评估使用 SSE 推送快照和事件，减少前端轮询请求（已实现 `/api/v1/stream`）。
- [x] 改进前端部署流程，采用原子目录切换，避免更新时短暂清空站点（`frontend/deploy.sh` 已通过暂存目录 + `mv --exchange` / 回滚备份实现原子切换；且默认发布已采用 `embedded-ui` 单二进制内嵌方案）。
- [ ] 扩充真实硬件兼容性矩阵和可重复验证记录。

## P3：新功能候选

- [x] 通知渠道：Webhook（含企微多预设）、企业微信自建应用（`[[wecom_apps]]`）、邮件与命令钩子（已实现，并锁定 `*_file` 仅限本地 TOML）。
- [ ] 可配置关机策略：持续时间、迟滞、组合条件和恢复取消规则。
- [x] 安全的关机演练模式（`[shutdown] execute = false`），不执行真实主机关机或 UPS 断电。
- [ ] 电池维护：定期自检（已支持读写自检计划 `APC_TEST_SCHEDULE`）、校准结果历史与换电提醒。
- [ ] 历史数据导出、时间聚合和能耗报表。
- [ ] 多 UPS 支持及冗余关机策略。

## v0.1.0 发布补充完成项

- [x] Linux 多架构打包与 CI/Release 验证（`amd64`、`arm64`、`armhf`）。
- [x] 共享 UPS 设备占用冲突检测（`/proc` 扫描、`device_conflict` 事件、健康检查字段、`--probe` 告警与前端横幅）。
- [x] 企业微信 Webhook 预设扩展与企业微信自建应用消息渠道（`[[wecom_apps]]`）。
- [x] 前端分包优化、预压缩 `.gz` 嵌入与 `ETag`/`304` 静态资源分发。
- [x] 模块化文档重写（`docs/` 专题参考、`README.zh-CN.md`、模板注释与 manpage 同步）。

## 已确认基线（2026-11-24 v0.1.0 准备基线）

- [x] `cargo test --all-targets --all-features`（Linux）：138 个测试通过（137 个库测试 + 1 个 `openapc-upsctl` CLI 测试）。
- [x] `cargo test`（2026-12-13 Windows）：147 个库单元测试通过。
- [x] `cargo fmt --all -- --check`：通过。
- [x] 严格 Clippy 检查（`--all-targets --all-features -- -D warnings`）：通过。
- [x] 前端 Vitest：25 个测试通过（3 个测试文件）。
- [x] 前端 ESLint（`--max-warnings=0`）与 `vue-tsc`：均 0 错误、0 警告通过。
- [x] 前端离线生产构建（`vite build` + 本地 Lucide 图标 + 系统字体）：通过。
- [x] Rust `--locked --features embedded-ui` release 构建与 Debian `.deb` 打包检查：通过（`openapc_0.1.0_amd64.deb`）。
- [x] Shell 脚本语法检查（`sh -n` / `bash -n`）：通过。
- [x] 真实 UPS 断电/恢复测试：已在 APC Back-UPS BK650M2_CH 实机完成验证。
