# 开发与构建

## 工具链与运行

需要 Rust 1.92 或更新版本。Windows 需要完整 MSVC 与 Windows SDK；macOS 需要 Xcode Command Line Tools；Linux 需要 OpenSSL 开发头文件及窗口、字体、XDG portal 等桌面依赖。

已配置工具链时运行：

```text
cargo run --locked --release
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
cargo fmt --all -- --check
```

Windows 辅助脚本会定位工具链、MSVC 和 SDK，并将产物留在 `local_artifacts/`：

```powershell
./scripts/build_windows.ps1 -Action build
./scripts/run_windows.ps1 -LocalProfile
./scripts/build_windows.ps1 -Action test
./scripts/build_windows.ps1 -Action clippy
```

`-LocalProfile` 使用独立开发数据。`--background` 启动到托盘，`--practice` 打开卡片，`--data-dir <目录>` 指定隔离数据目录。Windows 发布版默认在 exe 旁保存数据，普通开发构建使用系统应用数据目录。详见 [使用说明](user_guide.md)。

## 分发与检查

正式分发启用 `distribution`，先收集与最终 `Cargo.lock` 一致的许可原文，再生成内嵌声明。Windows 分发版使用静态 C 运行库，Linux AppImage 随发行提供运行时源码。构建命令和来源规则见 [分发清单](release_checklist.md) 和 [许可说明](licensing.md)。

Windows 的两种准备入口按用途区分：

- `./scripts/prepare_windows_preview.ps1` 使用本地构建生成体验目录，保留在 `local_artifacts/windows_package/`，包含图标、便携标记、数据目录与本地快捷方式。`-DesktopShortcut` 可创建桌面入口；原有指向该预览目录的桌面入口会随图标更新。`-SeedDataDirectory` 仅在尚无状态文件时复制指定的 `state.json`，不作为完整数据迁移工具。旧命令 `package_windows.ps1` 保留为参数兼容的入口。
- `./scripts/prepare_windows_release.ps1` 校验启用 `distribution` 的程序、固定提交、源码状态和内嵌许可，生成正式单文件附件。CI 使用这一入口，预览目录不作为 Release 附件。

预览说明只记录构建信息、数据位置和使用指南链接；具体操作统一维护在中英文使用指南中。准备预览目录不会自动启动 Try。

主窗口确认框、更新红点和操作菜单的回归使用无窗口软件渲染，不向系统发送鼠标键盘输入。正式分发工作流另在 GitHub 的隔离 Windows runner 中验证便携启动、实例转发、关闭到托盘、原生托盘菜单和练习方式同步，并随 CI 附件保存检查记录。

默认测试不主动打开桌面窗口。原生 GUI 检查需要显式选择，使用隔离配置；例如：

```powershell
./scripts/build_windows.ps1 -Action test -NativeChecks -NativeTest all
./scripts/build_windows.ps1 -Action test -NativeChecks -NativeTest native_desktop_theme
```

`all` 运行常规测试并编译原生检查；具体测试名见 `scripts/build_windows.ps1`。选择与改动有关的检查，Windows 的结果不替代 macOS/Linux 实机验收。

## 代码与数据

`src/` 包含题库、练习、学习状态、公式、窗口和持久化逻辑；`ui/` 定义 Slint 界面；`knowledge_packs/` 提供五个领域的入门示例与三份进阶模板；`scripts/` 负责构建、分发和检查。回归测试使用独立构造的数据，不读取个人题库。

`src/app.rs` 负责应用生命周期、托盘和共享资源。其私有模块放在 `src/app/`，按主窗口、知识包、题目编辑、图片、公式接入、练习窗口、设置和更新组织。`main_window.rs` 保留窗口创建、激活和关闭；其内部 `bindings.rs` 按功能注册事件，`view_model.rs` 生成列表、设置和待确认操作的显示状态。功能通过 `App` 内部协作，题库、判分、学习调度、存储和更新安装等领域逻辑仍由独立库模块负责。

`practice_window.rs` 保留闪卡创建、展示与关闭；其私有的 `bindings.rs` 注册界面和原生事件，`answer.rs` 处理输入、判分反馈及问题现场采集，`timing.rs` 管理提醒和自动收起，集中维护收起倒计时的启动、暂停、恢复与取消。菜单和图片预览通过该入口控制计时。`practice_menu.rs` 只分派具名菜单动作；动作和记录状态使用 Slint 导出的枚举，由 Rust 与界面共享。问题现场先冻结，再交给 `problem_report` 原子保存；记录包含当前显示内容与最近提交的输入，独立于题库和学习数据。

`ui/app.slint` 保留 Rust 侧使用的统一导出，窗口实现分别位于 `main_window.slint`、`practice_window.slint` 与 `app_shell.slint`。`pack_list.slint` 管理知识包列表的选中、滚动和键盘导航，焦点显示规则由 `controls.slint` 共享。选包更新题库视图，时间设置的菜单和保存动作共用 `src/app/settings.rs` 中的预设。`about.slint` 负责关于内容；弹出位置和文字测量由主窗口持有，保证更新状态变化时几何稳定。`tests/support/mod.rs` 共用无窗口渲染与输入驱动，各测试保留自己的界面夹具和行为断言。

`src/structured_math.rs` 负责结构化编辑器的宿主接入；其剪贴板适配与整段输入共用表达式规范化，保留组件的结构、选区与撤销语义。`src/text_history.rs` 只维护普通文字的有界撤销记录。原生检查按功能放在 `src/native_checks/`，`mod.rs` 保留共享窗口与输入驱动；测试通过当前可见的输入框和 ƒ 入口验证练习，不保留已退役的公式面板入口。

公式的序列化兼容与语法限制统一由 `src/math_latex.rs` 维护，不依赖渲染。`math_editor` 保留内容编辑的统一入口，内部按内容树与序列化（`node.rs`）、LaTeX 导入（`latex.rs`）、表达式语法（`parser.rs`）和编辑会话（`field.rs`）拆分。`plain` 用于可读标签，`editor_input`／`answer_input` 用于重新导入，`tex` 用于保存公式；不以显示标签替代结构化内容。结构化编辑器支持的公式在导入转换后须通过 `math_structure` 的结构一致性检查，否则保留原公式。

`formula` 按内容是否可完整表示选择渲染路径，统一返回数学图片、原生文字、逻辑尺寸和点击区域。私有的 `svg` 与 `structured` 实现共用 `output` 的坐标、边界和像素上限；中文等文字使用原生字体回退，所有显示层位于同一返回边界内。只为显示建立的占位内容不写回题库或编辑历史。语法有效仍可能无法排版，界面此时使用题目自带的文字标签。上述内部约定不改变知识包格式、草稿或学习记录。

知识包使用稳定的包与题目标识。导入、编辑和参与范围配置在校验、保存成功后生效，失败保留此前数据。公式判分保留绝对值、范数和有意义的分组。

答题先覆盖当前参与题目在所选题型下的首次作答，未作答题按最久未出现轮换；完成后使用固定默认参数的 FSRS 6 标量子集进行加权复习，并保留旧题轮换。时间和随机源由调用方提供；知识展示在读取学习状态前分流。个人状态独立保存，不随知识包导出。上游源码与许可见 [第三方声明](third_party_notices.md)。

关闭「弹出时自动聚焦」后，自动提醒显示完整题板，不请求系统焦点，出现或悬停不建立本次学习呈现记录；首次点击或从系统托盘进入时开始记录，点击选项的同一次操作即可作答。Windows 的输入保护在题板存续期间通过 [SetWinEventHook](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setwineventhook) 订阅前台窗口、鼠标捕获及光标显隐事件，使用 out-of-context 回调，不注入其他进程；在 UI 循环合并查询 `GetCursorInfo` 和 `GetGUIThreadInfo`。其他前台窗口隐藏光标、捕获鼠标或查询失败时，使用 Winit 的 `set_cursor_hittest(false)` 穿透鼠标，释放后恢复点击；题板本身已激活时保留正常输入。切回其他进程的置顶窗口后，以 `SetWindowPos` 和 `SWP_NOACTIVATE` 恢复题板层级，不移动、缩放或激活题板，保留本程序图片预览等窗口的层级。窗口收起即释放订阅，不轮询，不监听按键或游戏暂停菜单。游戏自绘光标或其他输入方式仍需实际验证。

Windows 在提醒到期时调用 [SHQueryUserNotificationState](https://learn.microsoft.com/en-us/windows/win32/api/shellapi/nf-shellapi-shqueryusernotificationstate)；`QUNS_ACCEPTS_NOTIFICATIONS` 允许提醒，`QUNS_BUSY` 只允许不自动聚焦的题板，以兼容无边框全屏窗口。系统报告独占 Direct3D 全屏、演示、锁屏、未知状态或查询失败时继续等待下一个提醒间隔，不补弹积压。macOS/Linux 暂无对应的游戏鼠标保护与全屏查询。自动提醒失败仅记日志并重排提醒，避免用错误对话框打断其他应用。`native_practice_focus` 用独立窗口检查实际输入去向、题板可见性、隐藏／释放光标、鼠标捕获、悬停、直接点击作答、系统托盘激活、环境阻止与实际计时器错误路径。

静态题面由 `src/media.rs` 管理：源 PNG／JPEG 在后台规范化为有界 PNG，以内容哈希保存到数据目录的 `media/`。库和草稿只记录资源标识，显示时只解码当前题；收起窗口释放像素。有图时文字题面可为空，列表保留带序号的图片题条目，练习与知识展示不保留文字高度和间距；判断模式仍显示其独立陈述。无图时继续要求非空题面，移除唯一题面图片时必须补回文字。

`Store` 负责将含图包组装为单个 JSON 或从中安装资源，`media` 传输字段不进入 `state.json`。导入、编辑失败保留原题库；清理只处理已识别且未被库、当前草稿或待确认导入引用的自有文件。修改图片或文字仍按原规则改变学习指纹。若明确只删除同一图片的冗余提示并希望保留记忆，须基于修改前后的完整题目核对每种题型的旧指纹，再显式迁移匹配的进度、作答记录与呈现标记；不复用不匹配的旧指纹，不仅复制原记录文件，也不全局忽略题面。格式与配额见 [知识包格式](knowledge_pack_format.md#题面图片与可携带资源)。Windows 可用 `./scripts/build_windows.ps1 -Action test -NativeChecks -NativeTest native_picture_questions` 验证隔离题库中的编辑、取消、保存、纯图与含文字布局、放大与资源清理；生成的截图留在 `local_artifacts/`。

后台、手动和下载前的检查共用 GitHub REST 端点 `/repos/Ethan-decoy/Try/releases/latest`。只接受已发布的正式版，按 SemVer 优先级与本机版本比较。API 限流时，读取同一仓库 `/releases/latest` 的网页跳转并校验标签。自动检查默认开启，启动后至少等待 30 秒，每 24 小时检查一次。日常检查遇到网络或服务端临时故障，一小时后补查一次，再恢复每日间隔。检查计划和最近一次成功结果保存在数据目录的 `update_check_state.json`，关闭主窗口或重启程序后仍可接续。手动检查可随时发起，同一时间只运行一个检查任务。

`update_check::tests::stable_rate_limit_uses_only_this_repositorys_latest_release` 用模拟响应覆盖正式通道的限流分支。可显式联网运行 `update_check::tests::live_release_check` 和 `update_check::tests::live_rate_limited_api_fallback`，分别验证 GitHub Latest API 和限流后的网页跳转。

Windows 窗口激活直接调用 [SetForegroundWindow](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setforegroundwindow)，避免 Winit 0.30 的 `focus_window()` 为取得前台权限而模拟 Alt 按下／释放，误触其他软件的全局快捷键。系统拒绝激活时仅请求窗口注意提示，保留系统焦点限制；自动提醒的聚焦开关与非聚焦输入保护继续生效。

## 应用内更新

`updater` 按固定仓库、版本标签及平台文件名下载校验文件和程序，不使用令牌。`update_transport` 共用系统 HTTPS／代理路径，只跟随白名单 GitHub HTTPS 主机的重定向。版本查询响应上限为 1 MiB，程序流式下载上限为 128 MiB。下载在后台执行，进度计时器仅在传输期间运行，取消、失败或正常退出会释放未交接的暂存目录。

`update_install` 用当前程序的临时副本执行一次性交接，Windows 等待原进程退出，Unix 在原数据锁与窗口释放后接收交接。Windows 替换 exe，macOS 校验并替换完整 app，Linux 使用原始 AppImage 路径并管理其子进程组。暂存目录位于安装位置旁边以支持同文件系统重命名。内部 job 限定目录、来源摘要、平台、随机凭据和配置备份名单；重启显式传入原数据目录，并保留原启动路径的形式。

新进程读入题库、建立窗口与托盘并进入事件循环后确认启动。确认前保留旧程序和三份 JSON 备份，推迟首次媒体清理；确认后回收暂存文件。安装位置旁的 `.try_update.lock` 使用文件锁串行化不同数据配置的更新，替换前再次核对原程序摘要。启动失败则停止本次新进程、在取得数据锁后恢复旧程序及 JSON，再启动旧版；恢复受阻时保留备份并显示位置。用户点击「下载并重启」开始更新，下载校验完成后自动交接退出，无需第二次确认。已有编辑阻止开始下载；下载期间新开的题目、公式、知识包元数据编辑或待确认导入会暂缓交接，保存或取消后由编辑状态事件继续，等待期间不轮询。取消与下载完成通过同一状态锁串行化，取消已校验的暂存也不会重启。自动检查仍只提示，不自行开始下载。

下载入口在点击后会于后台重新检查最新公开版本，再固定该版本下载、校验和安装；这次主动检查不受每日自动检查预算限制。确认版本时显示检查状态，失败时区分检查与下载阶段，均可重试；检查过程中也可取消，结果迟到不会继续下载或重启。检查失败不退回安装旧缓存目标；已无更新或公开版本被撤回时结束本次操作。日志区分自动、手动与下载前的检查，记录当前版本、缓存提示、实际下载目标、取消、校验就绪、安装请求与更新后的启动确认。

`native_update_check` 覆盖中英文进度、取消、窗口重建、失败、编辑保护、下载后自动退出交接和关于页固定几何；`native_update_edit_guard` 验证下载期间的多种编辑阻止重启、等待不轮询和编辑结束后自动继续；`native_update_latest_target` 验证旧缓存直接升级到新目标、每日预算不阻止主动检查、中英文阶段提示、重复点击合并、检查期间取消与窗口重建、检查失败不下载、无可用版本时结束及后续重试交接。`python scripts/check_in_app_update.py --executable <程序> --output <记录.json>` 在临时目录中验证实际替换、重启、配置／题库／图片保留及失败回退；macOS 传入 app，Linux 另以 `--helper` 指定 AppImage 内原生程序。Windows 使用 `./scripts/build_windows.ps1 -Action build -Distribution -Example update_driver` 构建独立交接样例，再给检查脚本传入 `--driver local_artifacts/target/x86_64-pc-windows-msvc/release/examples/update_driver.exe`，可同时验证父进程的真实暂存、握手与退出。该检查已接入三平台打包流程。生成的 job、截图、备份与记录不进入源码仓库。

## 公式输入接入

从 `0.4.0` 起，公式输入通过 `src/structured_math.rs` 连接独立的 `slint-math-input`：编辑、导航、结构选区、排版与历史由该模块管理，Try 提供主题、内容校验与应用策略。题目和练习卡片的 ƒ 在当前字段下方展开公式键盘，直接编辑排版后的公式，不创建独立窗口，也不显示 LaTeX 查看按钮。卡片随内容增高，高内容使用内部滚动；题目编辑器应用后写回选中内容，取消保留原稿。练习作答在同一个输入控件中直接编辑公式，ƒ 仅开合键盘；Enter 核对答案，未完成的结构提示补齐。普通文字继续使用原生输入和输入法。按钮中的说明使用原生文字与字体回退，界面从同一固定依赖内嵌 STIX Two Math，补全混合标签里的数学符号；数学预览将 Unicode 上下标简写转换为对应结构，避免把缺字方框画进图标。可运行 `./scripts/build_windows.ps1 -Action test -NativeChecks -NativeTest native_structured_math` 检查接入；ƒ 可以展开或收起键盘并保留未完成草稿；收起不应用或判题。卡片尺寸变化时保留角落或手动位置，临时边界避让不写成记忆位置。

## 翻译

界面使用 [English 目录](../translations/en.json)。新增 `@tr`／`tr!` 文案时同步目录，保持占位符不变。原始目录为 JSON，构建生成的 gettext 文件留在 Cargo 输出目录；知识包内容保持作者原语言。

## 仓库内容

按文件是否服务于当前使用、构建、验证、维护或许可决定是否跟踪。

| 内容 | 保留位置 |
| --- | --- |
| 产品介绍、下载入口、使用说明、AI 制作知识包说明、JSON 格式和公开模板 | Git 仓库；README 保持简洁，详细内容链接到对应文档 |
| 源码、界面、图标源文件、翻译、工具链配置和依赖锁文件 | Git 仓库 |
| 可重复的测试、独立测试数据、构建与打包脚本、CI 配置 | Git 仓库；生成的输出另行保存 |
| 构建与验证方法、贡献说明 | Git 仓库，供使用者和贡献者查阅 |
| 项目许可、第三方许可原文和必要声明 | Git 仓库，并按许可要求随程序分发 |
| 本地 AI 配置、私下产品设计与讨论、原始研究、AI 对话、历史方案、临时脚本、截图、单次验证结果、日志、缓存和 Git 备份 | 本地 AI 配置保持在 Git 忽略范围，其他资料存入 `local_artifacts/`；CI 结果也可保存为工作流附件 |
| 私人知识包、用户设置、学习记录、更新缓存和凭据 | 本地数据目录或 `local_artifacts/`，保持在跟踪范围之外 |
| 发布说明、可下载程序、校验和及必要分发文件 | GitHub Release。本地候选保存在 `local_artifacts/` |

需要公开的维护规则、必要实现理由与来源写入开发说明或相关代码注释；私下产品设计、未定方案与调查过程保存在本地。个人题库独立保存；测试数据须为测试目的单独构造，不能用私人题库替代。

清理时先确认引用和用途，再移出过期内容。检查 `.gitignore` 与待提交文件清单；忽略规则不会自动移除已跟踪文件，文件删除也不会清除旧提交中的内容。首版公开前须同时审阅将公开的提交历史。

公开主分支保存项目的提交历史。本地原型、检查点和历史备份分支留在本地，推送时明确选择分支或标签。

## 提交规范

初次克隆后配置仓库钩子与提交模板：

```powershell
./scripts/setup_git.ps1
```

macOS/Linux 或 Git Bash 使用 `sh scripts/setup_git.sh`。提交、版本选择与发布说明见[提交与发布规范](release_policy.md)。新路径使用小写 ASCII snake_case。

提交前运行与改动有关的检查：文档修改检查链接与一致性，代码修改执行相关测试、Clippy 和格式检查。单次生成记录按[仓库内容](#仓库内容)保存。

版本标签与程序来源的核对方式见[构建来源](release_checklist.md#构建来源)。

## 诊断

默认记录 Try 的 Info、Warning 和 Error，依赖仅记录 Warning 与 Error；`--diagnostics` 可启用 Try 的 Debug 日志。日志位于当前数据目录的 `logs/`，可能包含文件路径，分享前检查内容。用户配置、题库、学习状态与版本缓存的含义见 [使用说明](user_guide.md)。

更新助手在持有数据锁时，将安装失败的目标版本、阶段和回退结果追加到同一日志，启动新旧程序前关闭本地写入器；不记录交接凭据。日志不可写时继续执行安装或恢复。检查失败与错误提示不重复记警告，主动取消不作为失败，未完成编辑仅记 Debug。
