# Dubbo Service Navigator

本文件适用于 `openidea-dubbo-service-nav/` 全部源码。插件 ID `liteboy.dubbo-service-nav`，首版 `0.1.0`，Rust + WASM，OpenIDEA `^1.26`，MIT，分类 `frameworks`、`tools`。

## 边界与交付

- 零配置、离线、只读。仅分析当前项目及其模块的源码，不访问注册中心、外部配置中心、未打开仓库或其他窗口的源码；不上传代码、不执行项目代码、不修改业务文件。
- 首版权限 `project.read`（项目检索及源码读取）、`editor.read`（最新文本、选区与光标）均 required。不要申请写入、联网、进程或键盘监听权限。只有在实测无法可靠检测未保存变更时才评估增加 `events` 并说明范围。
- 仅在本目录工作。未经要求不改版本、提交、推送或发布。使用 UTF-8，用户提示使用中文。功能变更必须附测试，报告实际执行的命令与未验证项。
- 当前仓库从可独立测试的 Rust 核心起步。下文是实现与验收要求；接入 SDK 前不可宣称插件已可安装或真机验收通过。

## 首版范围

1. Java 中双向导航：消费者 → 提供者，提供者 → 消费者。识别 `org.apache.dubbo.config.annotation` 下的 `DubboService`、`DubboReference`、`Service`、`Reference` 以及 `com.alibaba.dubbo.config.annotation` 下的 `Service`、`Reference`。按具体版本验证注解允许的位置，再支持字段、setter、方法及构造器参数。泛化调用需要明确接口名。
2. 当前文档解析器先做词法扫描，过滤注释、字符、字符串和文本块；正确处理转义、多行属性、嵌套注解、数组、泛型和括号。正则只做预过滤。解析 package、import、作用域及声明范围，支持完整限定名、显式和通配导入。显式导入优先于通配；同名类型、Spring 或其他通配冲突无法排除时跳过，不凭简单名猜测。索引与编辑器共用解析规则。
3. 按 FQN 区分接口，同名不同包不匹配。显式 `interfaceClass` 与 `interfaceName` 一致时采用，不一致时要求选接口。多接口未明确指定时先选接口再列该接口的结果，用户选择不提升置信度。只按完整名排除确认的标记接口，例如 `java.io.Serializable`、`java.lang.Cloneable`。单接口默认暴露需验证版本；继承推断只列候选。外部 JAR 缺源码但存在明确 FQN 时可比较身份，不虚构跳转位置。
4. group、version 独立判定。明确不同的普通字面量排除；缺省、通配、常量、占位符等仅在版本语义和取值均已验证时归一化，否则降为候选并记录原因。拒绝执行表达式。timeout、retries、protocol、registry 不作为匹配键。静态匹配不保证运行时路由。
5. 后续再扩展 XML（service/ref → bean → Java，失败时降级 XML 锚点）、编程式 API、配置占位符、跨项目分组、Kotlin/Groovy 和服务总览。保持来源解析、匹配与宿主交互分离。

## 交互约定

- Java `gutter-actions` 只解析当前文档；不扫描项目、不补查类型、不弹窗。冷缓存、候选和无目标均可出现操作图标，同一行多个声明先选择锚点。接口声明仅走命令，不注册 `definition` 或 `line-markers`。普通非 Dubbo / Dubbo / 大型文档 P95 目标分别为 2 / 10 / 30 ms；遵守 50 ms 软、500 ms 硬预算。
- 命令面板和 `editor.title` 提供 `navigate`、`find-providers`、`find-consumers`、`reindex`。光标依据注解与所属声明范围定位，支持接口及其方法；无关位置给出提示。Gutter 参数只保存版本、相对路径、行、声明身份、角色与指纹。拒绝路径越界；点击时重新读取文档及锚点，不接受参数指定的目标路径。
- 用 `ui.pick-at` 显示等级、模块、接口、位置、group/version 和候选原因。精确优先，按模块、路径、位置稳定排序；按项目内真实声明身份去重后再分页，首屏 100 项。单候选也需显式确认。取消不跳转。无结果区分索引不完整、无法解析接口、属性不同、当前项目未找到源码。

## 索引与导航安全

- 首次导航按需索引。以项目根及打开实例隔离，禁止合并其他项目。先 `search_text` 搜索注解名和注解包（覆盖 FQN），再有界补查接口、父类及常量，按包名校验；禁止全量读取 Java 文件兜底。检查 `limit-hit`、搜索 10,000 条 / 4 MiB 限制、读取失败、超时和补查预算，无法证明完整时标记 Partial 并记录原因。
- 分开维护已发布与构建中快照。状态 Uninitialized → Building → Ready / Partial / Failed / Cancelled；变化后 Stale → Rebuilding。每次构建带唯一 buildId，开始、分批、发布及跳转前检查 generation；只原子发布同项目同任务的有效快照。变化重试最多两次，连续失败自动重试一次。取消、关闭、重开、回收或换任务后拒绝旧回调。
- 同项目合并请求，同窗口最新请求优先。插件实例串行执行；`tasks.begin` 仅延长预算。以每批 30 文件、10 次补查、30 ms 为初始目标，保存进度后用 `events.schedule`（至少 250 ms）让出实例。跨调用任务可用 `tasks.begin-detached`，不保留借用资源。回调重新获取项目并核验窗口；上下文丢失时提示再次点击，不延迟自动打开文件。单次宿主搜索耗时另测。
- 唯一自动跳转条件：Ready + Complete + Fresh + 恰好一个去重后的 Exact + 无其他有效候选 + 接口与属性明确 + 请求、源锚点、目标声明、项目版本全部复核通过。任何入口都必须走统一校验。Partial / Unknown 不直跳，Stale 先更新。选择器确认后再次核验目标；声明移动时只允许唯一重定位。未保存变更不能仅依赖 generation 或 TTL，必要时实时补查，无法证明唯一就禁止直跳。

## 验证清单

在仓库根目录运行 `cargo fmt --check`、`cargo test --offline`。工具链具备时运行 `cargo clippy --all-targets -- -D warnings`。接入宿主后追加 WASM 构建和 `openidea-plugin check`。单元测试应独立于真实业务仓库、网络及 IDE。

Windows 缺少 MSVC `link.exe` 时，使用已安装的 GNU 工具链和随附的 `rust-lld`，无需修改全局默认工具链。PowerShell：

```powershell
$toolchain = 'stable-x86_64-pc-windows-gnu'
$sysroot = rustc "+$toolchain" --print sysroot
$linker = "$sysroot/lib/rustlib/x86_64-pc-windows-gnu/bin/rust-lld.exe"
cargo "+$toolchain" --config "target.x86_64-pc-windows-gnu.linker='$linker'" test --offline
cargo check --target wasm32-wasip2 --offline
```

| 类别 | 必测场景 |
|---|---|
| JAVA | 新旧注解、FQN、通配、歧义、Spring 负例、注释和文本块、嵌套与多行、同一行多个锚点 |
| NAV | 双向、不同包、接口属性冲突、多接口、继承、动态值、唯一及多个 Exact、单候选、混合、去重和分页、目标删除 |
| IDX | 增删改名、移动、改版本和分组、切分支、未保存文本、构建中变化、跨项目、取消、回收、旧任务晚到、搜索截断 |
| PERF | 冷启动不扫项目、热缓存复用、批次让出、重复请求合并、切换编辑器、关闭项目、超时恢复 |

真机 Spike 验证：Gutter 图标共存与点击参数、`pick-at` 单项确认和两阶段选择、窗口上下文、未保存的其他文件、Timer 投递与回收、耗时、权限授权、Dubbo 各版本默认值和通配语义。单元测试不能替代真机验证。误直跳、跨项目污染、Spring 误识别、编辑路径项目扫描、无限重试或取消后迟到跳转均阻断发布。
