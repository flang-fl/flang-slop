package dev.flang.intellij

import com.intellij.openapi.editor.DefaultLanguageHighlighterColors as D
import com.intellij.openapi.editor.HighlighterColors
import com.intellij.openapi.editor.colors.TextAttributesKey
import com.intellij.openapi.editor.colors.TextAttributesKey.createTextAttributesKey
import com.intellij.openapi.fileTypes.SyntaxHighlighter
import com.intellij.openapi.fileTypes.SyntaxHighlighterBase
import com.intellij.openapi.fileTypes.SyntaxHighlighterFactory
import com.intellij.openapi.options.colors.AttributesDescriptor
import com.intellij.openapi.options.colors.ColorDescriptor
import com.intellij.openapi.options.colors.ColorSettingsPage
import com.intellij.openapi.project.Project
import com.intellij.openapi.vfs.VirtualFile
import com.intellij.psi.TokenType
import com.intellij.psi.tree.IElementType

object FlangColors {
    val KEYWORD = createTextAttributesKey("FLANG_KEYWORD", D.KEYWORD)
    val BUILTIN = createTextAttributesKey("FLANG_BUILTIN", D.METADATA)
    val IDENT = createTextAttributesKey("FLANG_IDENT", D.IDENTIFIER)
    val TYPE = createTextAttributesKey("FLANG_TYPE", D.CLASS_NAME)
    val FN_CALL = createTextAttributesKey("FLANG_FN_CALL", D.FUNCTION_CALL)
    val FN_DECL = createTextAttributesKey("FLANG_FN_DECL", D.FUNCTION_DECLARATION)
    val NUMBER = createTextAttributesKey("FLANG_NUMBER", D.NUMBER)
    val STRING = createTextAttributesKey("FLANG_STRING", D.STRING)
    val ESCAPE = createTextAttributesKey("FLANG_ESCAPE", D.VALID_STRING_ESCAPE)
    val INTERP = createTextAttributesKey("FLANG_INTERPOLATION", D.TEMPLATE_LANGUAGE_COLOR)
    val LINE_COMMENT = createTextAttributesKey("FLANG_LINE_COMMENT", D.LINE_COMMENT)
    val BLOCK_COMMENT = createTextAttributesKey("FLANG_BLOCK_COMMENT", D.BLOCK_COMMENT)
    val OPERATOR = createTextAttributesKey("FLANG_OPERATOR", D.OPERATION_SIGN)
    val PARENS = createTextAttributesKey("FLANG_PARENS", D.PARENTHESES)
    val BRACES = createTextAttributesKey("FLANG_BRACES", D.BRACES)
    val BRACKETS = createTextAttributesKey("FLANG_BRACKETS", D.BRACKETS)
    val COMMA = createTextAttributesKey("FLANG_COMMA", D.COMMA)
    val SEMICOLON = createTextAttributesKey("FLANG_SEMICOLON", D.SEMICOLON)
    val DOT = createTextAttributesKey("FLANG_DOT", D.DOT)
    val BAD = createTextAttributesKey("FLANG_BAD_CHARACTER", HighlighterColors.BAD_CHARACTER)
}

class FlangSyntaxHighlighter : SyntaxHighlighterBase() {
    override fun getHighlightingLexer() = FlangLexer()

    override fun getTokenHighlights(type: IElementType?): Array<TextAttributesKey> = pack(
        when (type) {
            FlangTokens.KEYWORD -> FlangColors.KEYWORD
            FlangTokens.BUILTIN -> FlangColors.BUILTIN
            FlangTokens.IDENT -> FlangColors.IDENT
            FlangTokens.TYPE_IDENT -> FlangColors.TYPE
            FlangTokens.FN_CALL -> FlangColors.FN_CALL
            FlangTokens.FN_DECL -> FlangColors.FN_DECL
            FlangTokens.NUMBER -> FlangColors.NUMBER
            FlangTokens.STRING -> FlangColors.STRING
            FlangTokens.STRING_ESCAPE -> FlangColors.ESCAPE
            FlangTokens.INTERP_OPEN, FlangTokens.INTERP_CLOSE -> FlangColors.INTERP
            FlangTokens.LINE_COMMENT -> FlangColors.LINE_COMMENT
            FlangTokens.BLOCK_COMMENT -> FlangColors.BLOCK_COMMENT
            FlangTokens.OPERATOR -> FlangColors.OPERATOR
            FlangTokens.LPAREN, FlangTokens.RPAREN -> FlangColors.PARENS
            FlangTokens.LBRACE, FlangTokens.RBRACE -> FlangColors.BRACES
            FlangTokens.LBRACKET, FlangTokens.RBRACKET -> FlangColors.BRACKETS
            FlangTokens.COMMA -> FlangColors.COMMA
            FlangTokens.SEMICOLON -> FlangColors.SEMICOLON
            FlangTokens.DOT -> FlangColors.DOT
            TokenType.BAD_CHARACTER -> FlangColors.BAD
            else -> null
        }
    )
}

class FlangSyntaxHighlighterFactory : SyntaxHighlighterFactory() {
    override fun getSyntaxHighlighter(project: Project?, virtualFile: VirtualFile?): SyntaxHighlighter = FlangSyntaxHighlighter()
}

class FlangColorSettingsPage : ColorSettingsPage {
    override fun getIcon() = FlangIcons.FILE
    override fun getHighlighter() = FlangSyntaxHighlighter()
    override fun getDisplayName() = "flang"
    override fun getAdditionalHighlightingTagToDescriptorMap() = null
    override fun getColorDescriptors(): Array<ColorDescriptor> = ColorDescriptor.EMPTY_ARRAY

    override fun getAttributeDescriptors() = arrayOf(
        AttributesDescriptor("Keyword", FlangColors.KEYWORD),
        AttributesDescriptor("Built-in (@name)", FlangColors.BUILTIN),
        AttributesDescriptor("Identifier", FlangColors.IDENT),
        AttributesDescriptor("Type name", FlangColors.TYPE),
        AttributesDescriptor("Function call", FlangColors.FN_CALL),
        AttributesDescriptor("Function declaration", FlangColors.FN_DECL),
        AttributesDescriptor("Number", FlangColors.NUMBER),
        AttributesDescriptor("String", FlangColors.STRING),
        AttributesDescriptor("String escape", FlangColors.ESCAPE),
        AttributesDescriptor("Interpolation braces", FlangColors.INTERP),
        AttributesDescriptor("Line comment", FlangColors.LINE_COMMENT),
        AttributesDescriptor("Block comment", FlangColors.BLOCK_COMMENT),
        AttributesDescriptor("Operator", FlangColors.OPERATOR),
        AttributesDescriptor("Braces and operators//Parentheses", FlangColors.PARENS),
        AttributesDescriptor("Braces and operators//Braces", FlangColors.BRACES),
        AttributesDescriptor("Braces and operators//Brackets", FlangColors.BRACKETS),
        AttributesDescriptor("Braces and operators//Comma", FlangColors.COMMA),
        AttributesDescriptor("Braces and operators//Semicolon", FlangColors.SEMICOLON),
        AttributesDescriptor("Braces and operators//Dot", FlangColors.DOT),
        AttributesDescriptor("Bad character", FlangColors.BAD),
    )

    override fun getDemoText() = """
        comp df = @import("df");
        comp coins = df.PerPlayer(DfNum) { name = "coins", saved = true };

        /* Runs when a player right-clicks. */
        fn on_click(e: df.events.RightClick) {
            let p = e.player();
            coins.add(p, 1);
            p.send("<gold>You have {coins.get(p)} coins\n");
        }

        comp build = comp fn(ctx: BuildContext) {
            match ctx {
                .DiamondFire(plot) => plot.handle(on_click),
                _ => {}
            }
        }
    """.trimIndent()
}
