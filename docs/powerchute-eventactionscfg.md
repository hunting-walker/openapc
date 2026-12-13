# PowerChute 1.3 Event Actions Reference

> Captured web UI reference from Windows PowerChute Serial Shutdown 1.3 at `https://<powerchute-host>:6547/eventactionscfg` (captured on 2026-06-23), kept as a reference for OpenAPC's event taxonomy and naming—not an OpenAPC configuration guide. Original PowerChute UI labels are preserved below.

Session-specific values such as `jsessionid`, `formtoken`, and `formtokenid` are intentionally omitted.

## Page Shape

- GET page: `/eventactionscfg`
- POST form action: `/seteventactionscfg`
- Form name: `eventActionsConfiguration`
- Event tables:
  - Critical: `criticalTable`
  - Warning: `warningTable`
  - Informational: `informationalTable`
- Action columns:
  - Logging: `new_value_logging_<event_oid>`
  - Email: `new_value_email_<event_oid>`
  - Shutdown: `new_value_shutdown_<event_oid>`
  - Command file: configured through the command-file dialog
- Event logging was configured on this capture: `resEventLoggingConfigured=true`

## Command File Dialog

- Dialog title: `命令文件执行`
- Available command file list: `default.cmd`
- Command file directory tooltip: `C:\Program Files\APC\PowerChute Serial Shutdown\agent\cmdfiles`
- Duration inputs:
  - `cmdfile_durationMin`, allowed `0..59`
  - `cmdfile_durationSec`, allowed `0..59`
- Runtime dialog state fields:
  - `cmdfile_oid`
  - `cmdfile_oid_dashed`
  - `cmdfile_checkbox`
  - `cmdfile_select`
  - `cmdfile_durationMin`
  - `cmdfile_durationSec`
- Hidden fields created when a command-file action is edited:
  - `new_value_cmdfile_checkbox_<event_oid>`
  - `new_value_cmdfile_listPosition_<event_oid>`
  - `new_value_cmdfile_durationMin_<event_oid>`
  - `new_value_cmdfile_durationSec_<event_oid>`

All captured command-file actions are available but disabled.

## Event Action Matrix

Legend:

- `on`: action enabled
- `off`: action allowed but disabled
- `n/a`: action not available for this event

### Critical

| OID | Event | Logging | Email | Shutdown | Command file | Description |
| --- | --- | --- | --- | --- | --- | --- |
| `.3.5.1.5.6.3` | 处于电池模式时通讯中断 | on | off | on | off | 发生问题导致 PowerChute 处于电池模式时与设备的通讯中断。 |
| `.3.5.1.5.3.3` | 电池电量不足 | on | off | on | off | UPS 已下降到电池电量不足信号时间以下。 |

### Warning

| OID | Event | Logging | Email | Shutdown | Command file | Description |
| --- | --- | --- | --- | --- | --- | --- |
| `.3.5.1.5.4.1` | 电池模式 | on | off | off | off | UPS 因停电而进入电池模式。这种情况也可能因电能质量不良而造成。 |
| `.3.5.1.5.3.4` | 电池放电结束 | on | off | n/a | off | UPS 处于联机状态，但其电池容量过低，无法作为停电时的输出电源。如果停电，PowerChute Serial Shutdown 将立即关闭系统。PowerChute Serial Shutdown 在校准运行时间后（使电池深度放电）会显示此状态，UPS 长时间停电后恢复在线操作时也会显示此状态。 |
| `.3.5.1.5.4.5` | 过载 | on | off | n/a | off | UPS 负载已超过 UPS 额定容量的 105%。 |
| `.3.5.1.5.2.1.2` | 自检失败 | on | off | n/a | off | UPS 未通过自检。如果再次发生这种情况，请联系 APC 客户支持部门。 |
| `.3.5.1.5.6.2` | 通讯中断 | on | off | n/a | off | PowerChute 与 UPS 之间的通讯已中断。 |
| `.3.5.1.5.3.18` | 已超出电池使用时间阈值 | on | off | off | off | 如果 UPS 处于电池模式且可用的电池时间少于用户配置的阈值，则将发生此事件。 |
| `.3.5.1.5.4.7` | 已超出输出负载阈值 | on | off | n/a | off | 连接到 UPS 的负载已超过用户定义的负载阈值。 |
| `.3.5.1.5.3.16` | 运行时间不足 | on | off | n/a | off | UPS 处于联机状态且低于用户配置的最小运行时间阈值。UPS 没有足够的运行时间来执行正常关机。 |
| `.3.5.1.5.3.1` | 电池需要更换 | on | off | n/a | off | UPS 电池需要更换。请联系 APC 客户支持部门。 |
| `.3.5.1.5.3.10` | 电池已断开 | on | off | n/a | off | 电池未连接到 UPS。 |
| `.3.5.1.5.15.2` | 无效配置文件 | on | off | n/a | off | 该 ini 文件内容无效。 |

### Informational

| OID | Event | Logging | Email | Shutdown | Command file | Description |
| --- | --- | --- | --- | --- | --- | --- |
| `.3.5.1.5.4.2` | 不再采用电池模式 | on | off | n/a | off | 市电已恢复；UPS 不再采用电池供电。 |
| `.3.5.1.5.4.6` | 过载已解决 | on | off | n/a | off | 过载情况已得到纠正。 |
| `.3.5.1.5.4.8` | 输出负载在范围内 | on | off | n/a | off | UPS 负载超出范围的情况已得到纠正。 |
| `.3.5.1.4.3` | 开始关机 | on | off | n/a | off | 系统已开始关机，以响应启用了关机服务器操作的事件。 |
| `.3.5.1.5.6.1` | 通讯已建立 | on | off | n/a | off | 已建立 PowerChute 与 UPS 之间的通讯。 |
| `.3.5.1.5.6.10` | 监控已开始 | on | off | n/a | off | UPS 监控已开始。 |
| `.3.5.1.5.6.9` | 监控已停止 | on | n/a | n/a | off | UPS 监控已停止。 |
| `.3.5.1.5.3.17` | 运行时间充足 | on | off | n/a | off | UPS 处于联机状态，其运行时间容量已达到用户配置的最小运行时间阈值。UPS 现在有足够的运行时间来执行正常关机。 |
| `.3.5.1.5.2.1.1` | 自检已通过 | on | off | n/a | off | UPS 已通过其内部诊断自检。 |
| `.3.5.1.5.2.1.3` | 自检已启动 | on | off | n/a | off | UPS 已开始其内部诊断自检。 |
| `.3.5.1.5.3.2` | 已更换电池 | on | off | n/a | off | UPS 电池已更换。 |
| `.3.5.1.5.3.11` | 电池已重新连接 | on | off | n/a | off | 已恢复电池与 UPS 之间的连接。 |
| `.3.5.1.5.15.3` | 配置文件已更改 | on | off | n/a | off | 该 ini 文件已被直接编辑。 |

## Initial Observations

- Logging is enabled for every captured event.
- Email is available for most events but disabled everywhere; `监控已停止` has no email action.
- Shutdown is available on four events and enabled on two critical events:
  - enabled: `处于电池模式时通讯中断`, `电池电量不足`
  - available but disabled: `电池模式`, `已超出电池使用时间阈值`
- Command-file execution appears available for every captured event, but disabled everywhere.
- The output-load pair maps cleanly to OpenAPC's output-load event threshold work:
  - warning: `已超出输出负载阈值`
  - informational recovery: `输出负载在范围内`
