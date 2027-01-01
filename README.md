# DBHub

基于 [GPUI](https://gpui.rs/) 的轻量桌面数据库客户端，支持 **SQLite / PostgreSQL / MySQL / MariaDB / Redis**，支持中文 / English 双语界面（默认中文）。

## 功能

- **连接管理**：新建、编辑、删除、测试连接；配置保存在本地 JSON。
- **SQL 数据库（SQLite / PostgreSQL / MySQL / MariaDB）**
  - 侧边栏展示表、视图和列信息（类型、主键、非空、默认值）。
  - 多行 SQL 编辑器，支持选区、剪贴板、IME 中文输入、`Ctrl+Enter` 执行。
  - 结果表格按类型着色，支持多语句脚本（同一批语句共享连接，事务可用）。
  - **表数据直接编辑**：点击侧边栏表名预览数据，双击单元格编辑，`Enter` 保存、`Esc` 取消；支持添加行、删除行（带确认）；执行 `CREATE`/`ALTER`/`DROP` 后自动刷新表结构。
  - 查询历史侧边栏，点击可重新载入 SQL。
- **Redis**
  - 连接支持 `AUTH`（可选用户名 + 密码）和 `SELECT` 指定 DB 编号。
  - 侧边栏通过 `SCAN` 列出键（最多 500 个），并显示类型。
  - 支持字符串键的查看与修改；支持 list / set / hash / zset 只读预览。
  - 支持新建字符串键、删除键（带确认）、刷新键列表。
- **双语界面**：侧边栏顶部的 `中文 / EN` 可切换，语言保存到 `settings.json`。

## 构建与运行

```bash
cargo run --release
```

发布构建（`[profile.release]`）以性能优先：`opt-level = 3`、`lto = "fat"`、`codegen-units = 1`、`panic = "abort"`、`strip = true`、关闭增量与调试信息。实测 `CARGO_BUILD_JOBS=6 cargo build --release` 约 5 分钟，二进制约 25 MB。

需要 Rust 1.85+（edition 2024）。Linux 上使用 GPUI 的 Wayland/X11 后端，运行时需要 `libxkbcommon`、`libfontconfig` 等系统库。

- 仓库中的 `.cargo/config.toml` 设置了 `RUST_FONTCONFIG_DLOPEN=1`，编译时不需要 `fontconfig` 开发包的 `.pc` 文件，运行时动态加载 `libfontconfig.so.1`。
- 开发构建（`[profile.dev]`）把依赖 `opt-level` 设为 1 并关闭调试信息，首次编译只有 GPUI + sqlx 等必要依赖，不再包含 DuckDB C++、MongoDB、Oracle 等重型组件；冷编译约 3–4 分钟，增量编译只需数秒，debug 二进制约 58 MB。
- 如需在本机进一步压榨运行时性能，可临时使用 `RUSTFLAGS="-C target-cpu=native" cargo build --release`（生成的二进制不再具有跨 CPU 可移植性）。

## 安装到系统（桌面方式）

Linux 下可用仓库自带的脚本一次完成「编译 + 安装二进制 + 图标 + 应用菜单项 + 桌面图标」：

```bash
# 构建 release 并安装（默认安装到 ~/bin/dbhub）
./packaging/install-desktop.sh

# 已构建过，只重新安装
SKIP_BUILD=1 ./packaging/install-desktop.sh
```

脚本会执行以下操作：

| 安装内容 | 目标路径 |
| --- | --- |
| 可执行文件 | `~/bin/dbhub` |
| 应用图标（32/48/64/128/256 PNG 与 SVG） | `~/.local/share/icons/hicolor/<尺寸>/apps/dbhub.png`、`scalable/apps/dbhub.svg` |
| 应用菜单项 | `~/.local/share/applications/dbhub.desktop` |
| 桌面快捷方式 | `~/Desktop/dbhub.desktop`（标记为可信） |

安装后会刷新桌面数据库、图标缓存与 KDE 的 sycoca 缓存，随后可从应用菜单或桌面图标启动 DBHub。

可通过环境变量覆盖安装位置：

```bash
DBHUB_BIN_DIR=/usr/local/bin ./packaging/install-desktop.sh
DBHUB_DESKTOP_DIR=~/桌面 ./packaging/install-desktop.sh
```

个性化说明：

- 启动器模板为 `packaging/dbhub.desktop`，其中的 `Exec`、`Icon` 会被脚本替换为实际安装路径。
- 启动器包含 `StartupWMClass=dbhub`，窗口创建时设置 `app_id = "dbhub"`，因此 Wayland 和 X11 下窗口图标、任务栏分组都能正确匹配；窗口图标同时内嵌了 256×256 PNG。
- 若修改了桌面启动器后菜单图标未刷新，可手动执行 `kbuildsycoca6 --noincremental` 或注销后重新登录。

## 使用

1. 点击侧边栏右上角 `+` 新建连接，选择 SQLite / PostgreSQL / MySQL / MariaDB / Redis。
2. 可先点 `测试连接`（Test Connection），再 `保存`（Save）。
3. 点击侧边栏中的连接进行连接：
   - SQL 连接：点击表名预览并编辑数据；点击 `▸` 展开列信息。
   - Redis 连接：点击左侧键查看/编辑；顶部可 `刷新键列表`、`新建键`。
4. 编写 SQL 后按 `Ctrl+Enter` 或点击 `运行`（Run）。
5. 数据表格中：双击单元格编辑，`Enter` 提交，`Esc` 取消；`添加行` 插入默认值行；行首 `×` 删除该行（需确认）。

### 表格编辑规则

- 仅当表有主键且不是视图时可编辑；视图或无主键表显示只读提示。
- 支持单列和复合主键；修改主键列后仍按原主键定位该行。
- 清空一个可空列的输入会写入 `NULL`；非空列则写入空字符串。
- 二进制列、超长/截断显示的单元格暂不支持内联编辑。
- 添加行使用 `INSERT ... DEFAULT VALUES`（MySQL 为 `() VALUES ()`）；表中存在无默认值的 `NOT NULL` 列时会显示数据库报错。
- 删除行和删除 Redis 键都需要二次确认。

## 快捷键

| 操作 | 快捷键 |
| --- | --- |
| 执行当前 SQL | `Ctrl+Enter` / `Cmd+Enter` |
| 全选 / 复制 / 粘贴 / 剪切 | `Ctrl+A/C/V/X`（macOS 用 `Cmd`） |
| 插入缩进（SQL / 多行编辑器） | `Tab` |
| 提交单元格编辑 | `Enter` |
| 取消单元格编辑 / 关闭弹窗 | `Esc` |

## 配置存储

- 连接：`$XDG_CONFIG_HOME/dbhub/connections.json`（默认 `~/.config/dbhub/connections.json`）
- 语言：同目录 `settings.json`

> 密码以明文保存在连接文件中，请自行保护文件权限。

## 项目结构

```
src/
  main.rs            窗口启动、快捷键绑定
  app.rs             主状态：连接、查询、表格编辑、Redis 操作
  app/
    sidebar.rs       侧边栏（连接、表/列、Redis 键、历史、语言切换）
    results.rs       SQL 编辑器区域、结果网格、内联编辑与行操作
    dialog.rs        连接对话框
    redis_view.rs    Redis 键详情、预览与新建键表单
    widgets.rs       按钮、字段、配色等 UI 辅助
  editor.rs          自绘单行/密码/多行文本输入组件（含 IME、提交事件）
  i18n.rs            中英文工具
  theme.rs           配色与字体
  storage.rs         连接与语言配置读写
  db/
    mod.rs           SQL 连接池、schema、查询执行、结果格式化、编辑字面量
    sql.rs           SQL 语句切分
    redis.rs         轻量 RESP 客户端（SCAN / GET / SET / DEL / TYPE / TTL 等）
assets/
  dbhub.svg          源图标
  dbhub-<尺寸>.png   32/48/64/128/256 多尺寸 PNG 图标（桌面与窗口图标）
packaging/
  dbhub.desktop      桌面启动器模板
  install-desktop.sh 桌面安装脚本（二进制、图标、菜单项、桌面图标）
```

## 测试

```bash
cargo test
```

默认覆盖：SQL 分句、SQL 字面量/标识符转义、SQLite 端到端（建表/事务/空结果/错误/大结果截断）、Redis 客户端协议（本地模拟 Redis 服务器，覆盖 AUTH/SELECT/PING/SET/GET/SCAN/TYPE/TTL/DEL 及 list/set/hash/zset 预览）。

PostgreSQL 与真实 Redis 测试默认忽略，可通过环境变量运行：

```bash
DBHUB_TEST_PG_HOST=127.0.0.1 DBHUB_TEST_PG_PORT=5432 \
DBHUB_TEST_PG_USER=postgres DBHUB_TEST_PG_DATABASE=postgres \
cargo test postgres_roundtrip -- --ignored --nocapture

DBHUB_TEST_REDIS_HOST=127.0.0.1 DBHUB_TEST_REDIS_PORT=6379 \
cargo test redis_roundtrip -- --ignored --nocapture
```

PostgreSQL 测试覆盖连接、schema、类型格式化、UPDATE/INSERT/DELETE 编辑 SQL 和事务。

## 已知限制

- 单次查询最多获取 5000 行，界面最多渲染前 200 行。
- Redis 目前仅支持明文 TCP，不支持 TLS；键列表最多 500 个；只支持字符串值编辑。
- SSH 隧道不实现（转发性能较差，本工具定位为轻量直连客户端）；自定义 SSL 证书、导入导出、结构设计等高级功能同样未实现。
- 少数特殊列类型（如 PostgreSQL 自定义类型）显示为 `<TYPE>`，也不支持内联编辑。

## License

本项目基于 [Apache License 2.0](./LICENSE) 发布。
