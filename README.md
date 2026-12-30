# Dubbo Service Navigator

在 OpenIDEA 中查找当前项目各 Java 模块的 Dubbo 提供者和消费者。插件在本地运行，只需要 `project.read`、`editor.read`，不连接注册中心。

## 使用

- 点击 `@DubboReference` 旁的蓝色箭头查找提供者，点击 `@DubboService` 旁的绿色箭头查找消费者。支持 Apache 和 Alibaba 旧版 `@Reference`、`@Service`，需要明确的包名证据。
- 四个命令（**Dubbo: 服务导航**、**Dubbo: 查找服务提供者**、**Dubbo: 查找服务消费者**、**Dubbo: 重建索引**）可从编辑器右键菜单的 **Dubbo** 子菜单、主菜单 **工具**、编辑器标签栏动作图标，或通过 **查找操作**（`Ctrl+Shift+A`，分类 `Dubbo`）执行。在接口或接口方法处执行 **Dubbo: 服务导航**，也可以直接选择查找方向。
- 首次查询建立索引。较大的项目会分批处理，完成后再次点击。切换分支、编辑其他文件或遇到不完整提示时，可执行 **Dubbo: 重建索引**。
- 完整、经校验且唯一的精确匹配可直达源码。多个声明、推断接口、缺省或动态属性需要确认。选择器每页显示 100 项。

## 分析范围

支持 Java 类、字段、单参数 setter、参数注解、显式接口名和类引用的常见写法。解析结果描述源码关系，不能预测运行时路由。参数注解的运行时支持取决于 Dubbo 版本。暂未解析 XML、配置中心、跨文件常量和父类继承链。依赖库中无本地源码的目标无法打开。

单文件限 1 MiB、10 万词法单元、256 个锚点；包含 Java Unicode 转义的文件暂跳过。搜索截断、无法读取、无法解析或候选文件超过 30 个导致无法同步复核时，禁用自动直跳。

## 开发验证

`cargo test` 运行规则和 SDK 模拟宿主测试。安装 `wasm32-wasip2` 后使用 `cargo build --target wasm32-wasip2 --release`，将生成的 `openidea_dubbo_service_nav.wasm` 复制到 `dist/plugin.wasm`，再执行 `openidea-plugin check .`。Windows 工具链说明见 AGENTS.md。
