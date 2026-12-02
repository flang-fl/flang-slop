package dev.flang.intellij.actions

import com.intellij.execution.configurations.GeneralCommandLine
import com.intellij.execution.process.CapturingProcessHandler
import com.intellij.notification.NotificationGroupManager
import com.intellij.notification.NotificationType
import com.intellij.openapi.actionSystem.ActionUpdateThread
import com.intellij.openapi.actionSystem.AnAction
import com.intellij.openapi.actionSystem.AnActionEvent
import com.intellij.openapi.actionSystem.CommonDataKeys
import com.intellij.openapi.fileEditor.FileDocumentManager
import com.intellij.openapi.progress.ProgressIndicator
import com.intellij.openapi.progress.Task
import com.intellij.openapi.project.Project
import com.intellij.openapi.vfs.LocalFileSystem
import com.intellij.openapi.vfs.VirtualFile
import dev.flang.intellij.FlangFileType
import dev.flang.intellij.settings.FlangToolchain
import java.io.File

/** Runs `flang build` on the program that contains the current file. */
abstract class FlangBuildAction(private val send: Boolean) : AnAction() {
    override fun getActionUpdateThread() = ActionUpdateThread.BGT

    override fun update(e: AnActionEvent) {
        e.presentation.isEnabledAndVisible = e.getData(CommonDataKeys.VIRTUAL_FILE)?.fileType == FlangFileType.INSTANCE
    }

    override fun actionPerformed(e: AnActionEvent) {
        val project = e.project ?: return
        val file = e.getData(CommonDataKeys.VIRTUAL_FILE) ?: return
        FileDocumentManager.getInstance().saveAllDocuments()
        val compiler = FlangToolchain.compiler(project)
        if (compiler == null) {
            notify(project, "flang compiler not found. Run `cargo build -p flang` or set its path in Settings | Languages & Frameworks | flang.", NotificationType.ERROR)
            return
        }
        val root = rootFile(file)
        object : Task.Backgroundable(project, if (send) "Building and sending ${root.name}" else "Building ${root.name}") {
            override fun run(indicator: ProgressIndicator) {
                val args = mutableListOf(compiler.path, "build", root.path)
                if (send) args += "--send"
                val cmd = GeneralCommandLine(args).withWorkDirectory(root.parent)
                val out = CapturingProcessHandler(cmd).runProcess(120_000)
                val text = (out.stdout + out.stderr).trim()
                val ok = out.exitCode == 0 && !out.isTimeout
                notify(
                    project,
                    "<pre>${escape(text.ifEmpty { if (ok) "done" else "exit code ${out.exitCode}" })}</pre>",
                    if (ok) NotificationType.INFORMATION else NotificationType.ERROR,
                )
                LocalFileSystem.getInstance().refreshAndFindFileByIoFile(File(root.path + ".df.json"))
            }
        }.queue()
    }

    /** The current file if it has a `build` entry, otherwise a sibling `.fl` file that does. */
    private fun rootFile(file: VirtualFile): File {
        val self = File(file.path)
        if (hasBuild(self)) return self
        var dir = self.parentFile
        while (dir != null) {
            val candidate = dir.listFiles { f -> f.extension == "fl" && f != self && hasBuild(f) }?.minByOrNull { it.name }
            if (candidate != null) return candidate
            if (File(dir, "Cargo.toml").exists() || File(dir, ".git").exists()) break
            dir = dir.parentFile
        }
        return self
    }

    private fun hasBuild(f: File) = runCatching {
        f.readLines().any { val l = it.trimStart(); l.startsWith("comp build") || l.startsWith("fn build") }
    }.getOrDefault(false)

    private fun escape(s: String) = s.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;")

    private fun notify(project: Project, content: String, type: NotificationType) {
        NotificationGroupManager.getInstance().getNotificationGroup("flang")
            .createNotification("flang", content, type)
            .notify(project)
    }
}

class BuildAction : FlangBuildAction(send = false)

class BuildAndSendAction : FlangBuildAction(send = true)
