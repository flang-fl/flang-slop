package dev.flang.intellij

import com.intellij.extapi.psi.ASTWrapperPsiElement
import com.intellij.extapi.psi.PsiFileBase
import com.intellij.lang.ASTNode
import com.intellij.lang.BracePair
import com.intellij.lang.CodeDocumentationAwareCommenter
import com.intellij.lang.Language
import com.intellij.lang.ParserDefinition
import com.intellij.lang.PairedBraceMatcher
import com.intellij.lang.PsiParser
import com.intellij.codeInsight.editorActions.SimpleTokenSetQuoteHandler
import com.intellij.lexer.Lexer
import com.intellij.openapi.fileTypes.LanguageFileType
import com.intellij.openapi.project.Project
import com.intellij.openapi.util.IconLoader
import com.intellij.psi.FileViewProvider
import com.intellij.psi.PsiElement
import com.intellij.psi.PsiFile
import com.intellij.psi.tree.IElementType
import com.intellij.psi.tree.IFileElementType
import com.intellij.psi.tree.TokenSet
import javax.swing.Icon

object FlangLanguage : Language("flang") {
    private fun readResolve(): Any = FlangLanguage
}

object FlangIcons {
    @JvmField
    val FILE: Icon = IconLoader.getIcon("/icons/flang.svg", FlangIcons::class.java)
}

class FlangFileType private constructor() : LanguageFileType(FlangLanguage) {
    override fun getName() = "flang"
    override fun getDescription() = "flang source"
    override fun getDefaultExtension() = "fl"
    override fun getIcon(): Icon = FlangIcons.FILE

    companion object {
        @JvmField
        val INSTANCE = FlangFileType()
    }
}

class FlangFile(viewProvider: FileViewProvider) : PsiFileBase(viewProvider, FlangLanguage) {
    override fun getFileType() = FlangFileType.INSTANCE
    override fun toString() = "flang file"
}

/**
 * A flat PSI: the language server does all semantic work, so the IDE only
 * needs tokens for highlighting, brace matching, and commenting.
 */
class FlangParserDefinition : ParserDefinition {
    override fun createLexer(project: Project?): Lexer = FlangLexer()

    override fun createParser(project: Project?): PsiParser = PsiParser { root, builder ->
        val mark = builder.mark()
        while (!builder.eof()) builder.advanceLexer()
        mark.done(root)
        builder.treeBuilt
    }

    override fun getFileNodeType(): IFileElementType = FILE
    override fun getCommentTokens(): TokenSet = FlangTokens.COMMENTS
    override fun getStringLiteralElements(): TokenSet = FlangTokens.STRINGS
    override fun createElement(node: ASTNode): PsiElement = ASTWrapperPsiElement(node)
    override fun createFile(viewProvider: FileViewProvider): PsiFile = FlangFile(viewProvider)

    companion object {
        val FILE = IFileElementType(FlangLanguage)
    }
}

class FlangCommenter : CodeDocumentationAwareCommenter {
    override fun getLineCommentPrefix() = "// "
    override fun getBlockCommentPrefix() = "/*"
    override fun getBlockCommentSuffix() = "*/"
    override fun getCommentedBlockCommentPrefix(): String? = null
    override fun getCommentedBlockCommentSuffix(): String? = null
    override fun getLineCommentTokenType(): IElementType = FlangTokens.LINE_COMMENT
    override fun getBlockCommentTokenType(): IElementType = FlangTokens.BLOCK_COMMENT
    override fun getDocumentationCommentTokenType(): IElementType? = null
    override fun getDocumentationCommentPrefix(): String? = null
    override fun getDocumentationCommentLinePrefix(): String? = null
    override fun getDocumentationCommentSuffix(): String? = null
    override fun isDocumentationComment(element: com.intellij.psi.PsiComment?) = false
}

class FlangBraceMatcher : PairedBraceMatcher {
    override fun getPairs() = arrayOf(
        BracePair(FlangTokens.LBRACE, FlangTokens.RBRACE, true),
        BracePair(FlangTokens.LPAREN, FlangTokens.RPAREN, false),
        BracePair(FlangTokens.LBRACKET, FlangTokens.RBRACKET, false),
        BracePair(FlangTokens.INTERP_OPEN, FlangTokens.INTERP_CLOSE, false),
    )

    override fun isPairedBracesAllowedBeforeType(lbraceType: IElementType, contextType: IElementType?) = true
    override fun getCodeConstructStart(file: PsiFile?, openingBraceOffset: Int) = openingBraceOffset
}

class FlangQuoteHandler : SimpleTokenSetQuoteHandler(FlangTokens.STRING)
