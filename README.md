# 发邮件

一个用于批量发送 HTML 通知邮件的 Windows 桌面应用。名单从 Excel 导入，邮件内容继续使用项目原有的三份富文本模板。

## 功能

- 面试批次：向名单中的所有收件人发送面试通知。
- 录取批次：根据“录取部门”自动发送录取或未录取通知。
- 导入前校验 Excel 列名，跳过没有邮箱的行。
- 发送前逐封预览替换姓名、部门和群号后的 HTML 邮件。
- 展示实时发送进度、单封状态和最终成功/失败数量。
- SMTP 服务器与发件邮箱保存在本机，邮箱授权码仅在当前运行期间保留。

## Excel 格式

面试名单至少需要“姓名”和“邮箱”列。录取名单需要“姓名”、“邮箱”、“录取部门”和“群号”列。“录取部门”为空或填写“无”时，应用会发送未录取通知。

- 导入首张工作表的所有行，包括筛选后隐藏的行。如只需给部分人发送，请将目标行复制到单独工作簿再导入。
- 必填列名不能重复。空邮箱行仍会跳过，每个非空邮箱单元格只填写一个地址。有邮箱的行要填写姓名，录取行还需提供群号。群号若有前导零，请在 Excel 中按文本保存。
- 同一批次每个邮箱只保留一行。检查重复时忽略大小写、首尾空格和显示名称。邮箱错误、重复、通知冲突或缺少必要内容时，应用列出行号，保留预览并暂停整批发送。请在原表核对并修改，再点击“更换”重新导入。
- 在同一次导入中，点击“重试失败项”只处理上一轮明确失败的行。已成功的行保留状态，全部成功后发送按钮会停用。最终结果不完整时，请先核对已发记录。切换批次、重新导入或重启都会重置这批记录，重新导入前请排除已成功的收件人。

## 开发

建议使用与发布流程一致的 Node.js 24、pnpm 11.7.0 和稳定版 Rust（Windows x64 MSVC 工具链）。Windows 还需要 Visual Studio C++ 生成工具和 WebView2。pnpm 版本以 `package.json` 的 `packageManager` 字段为准。

```powershell
pnpm install --frozen-lockfile
pnpm tauri dev
```

提交前可以在项目根目录运行以下检查。

```powershell
pnpm test
cargo test --locked --manifest-path src-tauri/Cargo.toml
pnpm build
```

## 构建 Windows 安装包

```powershell
pnpm tauri build --ci --target x86_64-pc-windows-msvc --bundles nsis -- --locked
```

Tauri 会先运行 `pnpm build` 构建前端。上面的命令将安装包写入 `src-tauri/target/x86_64-pc-windows-msvc/release/bundle/nsis/`，主程序位于同一目标的 `release/mail-sender.exe`。

## 发布版本

发布前同步更新 `package.json`、`src-tauri/tauri.conf.json` 和 `src-tauri/Cargo.toml` 的版本号。运行 `cargo check --manifest-path src-tauri/Cargo.toml` 同步 Rust 锁文件，检查并提交版本变更和 `src-tauri/Cargo.lock`。例如，版本 `2.1.2` 对应标签 `v2.1.2`。

只在确定要正式发布新版本时执行以下命令。标签取自当前版本号。

```powershell
$version = (Get-Content -LiteralPath package.json -Raw | ConvertFrom-Json).version
git tag "v$version"
if ($LASTEXITCODE -eq 0) {
  git push origin "refs/tags/v$version"
}
```

推送 `v*` 标签后，工作流核对标签和三处版本号，依次运行前端与 Rust 测试，再构建 Windows x64 NSIS 安装包。只有上述步骤全部成功，发布任务才会创建或更新该标签的正式 GitHub Release，并附上安装程序。删除标签不会触发重新发布。

## 邮件模板

模板位于 `web/`，支持变量 `{{name}}`、`{{department}}`、`{{qqGroupId}}`。修改模板后需要重新构建应用。
