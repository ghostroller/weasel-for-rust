# 候选规则命令行

`WeaselRsDeployer.exe /rules` 与“权重”页共用 AI 拼音规则。适用于脚本、Agent 和终端，读取 Rust 小狼毫用户目录中已保存的分数、置顶和隐藏规则。不会列出尚未保存的窗口草稿，也不会列出没有规则的普通候选。

## 调用

在仓库根目录使用 PowerShell 7。已编译时可跳过第一行。

```powershell
cargo build --locked --release -p weasel-deployer
$cli = (Resolve-Path '.\target\release\WeaselRsDeployer.exe').Path
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
& $cli /rules help
& $cli /rules list
& $cli /rules get m
& $cli /rules add hide m 呒 --dry-run
& $cli /rules update weight m 吗 12 --dry-run
```

也可以直接调用包含此功能的已安装版本。构建目录旁没有 `data` 时会查找本机 Rust 小狼毫的注册安装目录。旧版设置程序遇到未知选项可能会弹出窗口，调用前请确认版本。自动化程序可直接以参数数组启动进程，每个词单独占一个参数。

读取和试运行不会写配置、通知设置窗口或部署。试运行返回修改后将保存的规则，不计算候选名次。确认需要应用时，去掉末尾的 `--dry-run`。仅当规则实际改变时才保存并自动部署一次。为保护未保存的草稿，实际写入前请关闭设置窗口。

## 命令

| `/rules` 后的参数 | 行为 |
| --- | --- |
| `list` | 列出全部规则，按输入码排序 |
| `get m` | 读取指定输入码，无规则时三个列表为空 |
| `add weight m 吗 10` | 新增加分，分数可以是负数或小数 |
| `update weight m 吗 12` | 修改已有分数 |
| `add pin m 吗` | 置于首位，可在末尾指定位置，如 `2` |
| `update pin m 吗 2` | 将已有置顶词移到置顶列表的第二位 |
| `add hide m 呒` | 隐藏该词 |
| `update hide m 呒 --word 呣` | 把隐藏对象改为“呣” |
| `remove pin m 吗` | 取消置顶。将 `pin` 换成 `weight` 或 `hide` 可移除分数或恢复显示 |
| `import [文件] [--group single\|full\|short\|all]` | 导入雾凇置顶规则，默认只选单字母 |
| `undo-import` | 撤销最近一次成功导入中仍未改动的置顶规则 |

输入码为 1 至 40 个小写英文字母。候选文字区分大小写。分数必须是有限非零数，清除时用 `remove weight`。置顶位置从 1 开始且不能留空位。三类规则都支持在 `update` 的可选数值之后用 `--word` 修改目标词。不能同时置顶和隐藏同一个词。导入雾凇后，手动修改过置顶或隐藏的输入码将从该批次的撤销范围中移除。

## 从雾凇方案文件导入

显式指定包含 `pin_cand_filter` 列表的 YAML 文件。只读规则数据，不执行 Lua。省略文件时，按与设置页相同的顺序查找已部署的雾凇方案和源方案。显式文件读取失败时会返回错误。

```powershell
$schema = Join-Path $env:APPDATA 'Rime\build\rime_ice.schema.yaml'
& $cli /rules import $schema --group single --dry-run
& $cli /rules import $schema --group single
& $cli /rules undo-import --dry-run
```

`single` 选择单字母，`full` 选择全拼，`short` 选择简拼（包括从多音节拼写派生的简码），`all` 选择全部。已有置顶或隐藏的输入码整条保留，原有分数继续生效。导入结果的 `rules` 是本批受影响的输入码及修改后的规则，`count` 是这些输入码的数量，`preserved` 列出组内已有个人规则的输入码，`skipped` 为源列表中重复或无效的条目数。

成功新增时整批只保存和部署一次。重复导入没有新增项时不会写文件，也不会替换上一次的撤销记录。CLI 和设置页共享最近一次导入记录。运行 `/rules undo-import` 可以撤销该批次中仍未改动的置顶，保留已有的分数和后来手动编辑过的置顶、隐藏规则。

## Agent 如何处理结果

标准输出为一行 UTF-8 JSON。下面是试算新增隐藏规则的示例。

```json
{"ok":true,"changed":true,"dry_run":true,"saved":false,"deployed":false,"rules":[{"code":"m","scores":[{"word":"吗","score":10.0}],"pinned":["吗"],"hidden":["呒"]}]}
```

- 退出码 `0` 表示成功。`changed` 表示与原规则有差异，`saved` 表示已写入，`deployed` 表示部署成功。试运行和同值更新的后两项均为 `false`。
- 退出码 `2` 表示参数错误。根据 `usage` 修正调用。
- 退出码 `1` 表示操作失败。读取 `error.code` 和 `error.message`。遇到 `already_exists`、`not_found`、`conflict` 或 `out_of_range`，先用 `get` 核对现有规则。遇到 `settings_open` 或 `busy`，等窗口关闭或部署结束后重试。
- `invalid_config`、`data_missing`、`save_failed` 表示没有保存。若返回 `deploy_failed` 且 `saved=true`，规则已写入，处理部署问题后用安装目录中的 `WeaselRsDeployer.exe /deploy` 重新部署，避免重复新增。

隔离测试时可在 `/rules` 前加入 `/sandbox <目录>`。测试根目录下的 `data` 放方案资源，`user` 放测试配置。隔离模式不会回退到本机安装数据。
