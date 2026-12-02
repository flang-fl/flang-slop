package dev.flang.intellij.settings

import com.intellij.openapi.application.ApplicationManager
import com.intellij.openapi.components.PersistentStateComponent
import com.intellij.openapi.components.State
import com.intellij.openapi.components.Storage
import com.intellij.openapi.options.Configurable
import com.intellij.openapi.project.Project
import com.intellij.openapi.project.ProjectManager
import com.intellij.execution.configurations.PathEnvironmentVariableUtil
import com.intellij.ui.components.JBTextField
import com.intellij.util.ui.FormBuilder
import com.intellij.platform.lsp.api.LspServerManager
import dev.flang.intellij.lsp.FlangLspServerSupportProvider
import java.io.File
import javax.swing.JComponent

@State(name = "FlangSettings", storages = [Storage("flang.xml")])
class FlangSettings : PersistentStateComponent<FlangSettings.State> {
    class State {
        /** Path to `flang-lsp`; empty means search the project and PATH. */
        var serverPath: String = ""
        /** Path to the `flang` compiler; empty means search the project and PATH. */
        var compilerPath: String = ""
    }

    private var state = State()
    override fun getState() = state
    override fun loadState(state: State) {
        this.state = state
    }

    companion object {
        fun get(): FlangSettings = ApplicationManager.getApplication().getService(FlangSettings::class.java)
    }
}

/** Finds the flang executables: configured path, the project's Cargo target dir, PATH, then ~/.cargo/bin. */
object FlangToolchain {
    fun server(project: Project): File? = find(project, "flang-lsp", FlangSettings.get().state.serverPath)
    fun compiler(project: Project): File? = find(project, "flang", FlangSettings.get().state.compilerPath)

    private fun find(project: Project, name: String, configured: String): File? {
        if (configured.isNotBlank()) return File(configured).takeIf { it.canExecute() }
        val exe = if (System.getProperty("os.name").startsWith("Windows")) "$name.exe" else name
        val inProject = project.basePath?.let { base ->
            listOf("target/debug", "target/release")
                .map { File(base, "$it/$exe") }
                .filter { it.canExecute() }
                .maxByOrNull { it.lastModified() }
        }
        return inProject
            ?: PathEnvironmentVariableUtil.findInPath(exe)
            ?: File(System.getProperty("user.home"), ".cargo/bin/$exe").takeIf { it.canExecute() }
    }
}

class FlangConfigurable : Configurable {
    private val server = JBTextField()
    private val compiler = JBTextField()

    override fun getDisplayName() = "flang"

    override fun createComponent(): JComponent {
        server.emptyText.text = "Search target/{debug,release}, PATH, ~/.cargo/bin"
        compiler.emptyText.text = "Search target/{debug,release}, PATH, ~/.cargo/bin"
        return FormBuilder.createFormBuilder()
            .addLabeledComponent("Language server (flang-lsp):", server)
            .addLabeledComponent("Compiler (flang):", compiler)
            .addComponentFillVertically(javax.swing.JPanel(), 0)
            .panel
    }

    override fun isModified(): Boolean {
        val s = FlangSettings.get().state
        return server.text != s.serverPath || compiler.text != s.compilerPath
    }

    override fun apply() {
        val s = FlangSettings.get().state
        s.serverPath = server.text.trim()
        s.compilerPath = compiler.text.trim()
        for (project in ProjectManager.getInstance().openProjects) {
            LspServerManager.getInstance(project).stopAndRestartIfNeeded(FlangLspServerSupportProvider::class.java)
        }
    }

    override fun reset() {
        val s = FlangSettings.get().state
        server.text = s.serverPath
        compiler.text = s.compilerPath
    }
}
