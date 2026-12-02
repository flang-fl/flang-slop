package dev.flang.intellij.lsp

import com.intellij.execution.ExecutionException
import com.intellij.execution.configurations.GeneralCommandLine
import com.intellij.openapi.project.Project
import com.intellij.openapi.vfs.VirtualFile
import com.intellij.platform.lsp.api.LspServerSupportProvider
import com.intellij.platform.lsp.api.ProjectWideLspServerDescriptor
import dev.flang.intellij.FlangFileType
import dev.flang.intellij.settings.FlangToolchain

class FlangLspServerSupportProvider : LspServerSupportProvider {
    override fun fileOpened(
        project: Project,
        file: VirtualFile,
        serverStarter: LspServerSupportProvider.LspServerStarter,
    ) {
        if (file.fileType == FlangFileType.INSTANCE) {
            serverStarter.ensureServerStarted(FlangLspServerDescriptor(project))
        }
    }
}

class FlangLspServerDescriptor(project: Project) : ProjectWideLspServerDescriptor(project, "flang") {
    override fun isSupportedFile(file: VirtualFile) = file.fileType == FlangFileType.INSTANCE

    override fun createCommandLine(): GeneralCommandLine {
        val server = FlangToolchain.server(project)
            ?: throw ExecutionException(
                "flang-lsp not found. Run `cargo build -p flang-lsp` in the flang repository, " +
                    "or set its path in Settings | Languages & Frameworks | flang."
            )
        return GeneralCommandLine(server.path).withWorkDirectory(project.basePath)
    }
}
