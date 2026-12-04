package dev.flang.intellij.lsp

import com.intellij.execution.ExecutionException
import com.intellij.execution.configurations.GeneralCommandLine
import com.intellij.openapi.project.Project
import com.intellij.openapi.vfs.VirtualFile
import com.intellij.platform.lsp.api.LspServerSupportProvider
import com.intellij.platform.lsp.api.ProjectWideLspServerDescriptor
import com.intellij.platform.lsp.api.customization.LspCustomization
import com.intellij.platform.lsp.api.customization.LspRenameCustomizer
import com.intellij.platform.lsp.api.customization.LspRenameSupport
import com.intellij.psi.PsiFile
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

    // The platform only renames through the server in plain-text files by
    // default; flang files have their own language, so opt in.
    override val lspCustomization: LspCustomization = object : LspCustomization() {
        override val renameCustomizer: LspRenameCustomizer = object : LspRenameSupport() {
            override fun shouldRunRename(psiFile: PsiFile): Boolean = psiFile.fileType == FlangFileType.INSTANCE
        }
    }

    override fun createCommandLine(): GeneralCommandLine {
        val server = FlangToolchain.server(project)
            ?: throw ExecutionException(
                "flang-lsp not found. Run `cargo build -p flang-lsp` in the flang repository, " +
                    "or set its path in Settings | Languages & Frameworks | flang."
            )
        return GeneralCommandLine(server.path).withWorkDirectory(project.basePath)
    }
}
