package dev.flang.intellij

import com.intellij.lexer.LexerBase
import com.intellij.psi.TokenType
import com.intellij.psi.tree.IElementType
import com.intellij.psi.tree.TokenSet

class FlangTokenType(debugName: String) : IElementType(debugName, FlangLanguage)

object FlangTokens {
    @JvmField val LINE_COMMENT = FlangTokenType("LINE_COMMENT")
    @JvmField val BLOCK_COMMENT = FlangTokenType("BLOCK_COMMENT")
    @JvmField val KEYWORD = FlangTokenType("KEYWORD")
    @JvmField val BUILTIN = FlangTokenType("BUILTIN")
    @JvmField val IDENT = FlangTokenType("IDENT")
    @JvmField val TYPE_IDENT = FlangTokenType("TYPE_IDENT")
    @JvmField val FN_CALL = FlangTokenType("FN_CALL")
    @JvmField val FN_DECL = FlangTokenType("FN_DECL")
    @JvmField val NUMBER = FlangTokenType("NUMBER")
    @JvmField val STRING = FlangTokenType("STRING")
    @JvmField val STRING_ESCAPE = FlangTokenType("STRING_ESCAPE")
    @JvmField val INTERP_OPEN = FlangTokenType("INTERP_OPEN")
    @JvmField val INTERP_CLOSE = FlangTokenType("INTERP_CLOSE")
    @JvmField val LPAREN = FlangTokenType("(")
    @JvmField val RPAREN = FlangTokenType(")")
    @JvmField val LBRACE = FlangTokenType("{")
    @JvmField val RBRACE = FlangTokenType("}")
    @JvmField val LBRACKET = FlangTokenType("[")
    @JvmField val RBRACKET = FlangTokenType("]")
    @JvmField val COMMA = FlangTokenType(",")
    @JvmField val SEMICOLON = FlangTokenType(";")
    @JvmField val DOT = FlangTokenType(".")
    @JvmField val OPERATOR = FlangTokenType("OPERATOR")

    val COMMENTS: TokenSet = TokenSet.create(LINE_COMMENT, BLOCK_COMMENT)
    val STRINGS: TokenSet = TokenSet.create(STRING)

    val KEYWORDS = setOf(
        "fn", "comp", "inline", "let", "mut", "if", "else", "while", "for", "in", "break", "continue",
        "return", "match", "struct", "union", "enum", "trait", "impl", "true", "false", "Self", "_",
    )
}

/**
 * Hand-written lexer mirroring the compiler's `logos` lexer, plus string
 * interpolation: `"a {x} b"` lexes as string text, `{`, the tokens of `x`, `}`,
 * and string text.
 *
 * State: 0 = code, 1 = inside string text, 2 + n = inside an interpolation
 * with `n` unclosed nested braces.
 */
class FlangLexer : LexerBase() {
    private var buffer: CharSequence = ""
    private var end = 0
    private var tokenStart = 0
    private var tokenEnd = 0
    private var tokenType: IElementType? = null
    private var state = 0
    private var stateAtToken = 0
    private var afterFn = false

    override fun start(buffer: CharSequence, startOffset: Int, endOffset: Int, initialState: Int) {
        this.buffer = buffer
        this.end = endOffset
        this.tokenEnd = startOffset
        this.state = initialState
        this.afterFn = false
        advance()
    }

    override fun getState() = stateAtToken
    override fun getTokenType() = tokenType
    override fun getTokenStart() = tokenStart
    override fun getTokenEnd() = tokenEnd
    override fun getBufferSequence() = buffer
    override fun getBufferEnd() = end

    override fun advance() {
        tokenStart = tokenEnd
        stateAtToken = state
        if (tokenStart >= end) {
            tokenType = null
            return
        }
        if (state == 1) lexString() else lexCode()
    }

    private fun at(i: Int): Char = if (i < end) buffer[i] else '\u0000'

    private fun lexString() {
        var i = tokenStart
        when (at(i)) {
            '"' -> { tokenEnd = i + 1; tokenType = FlangTokens.STRING; state = 0; return }
            '\\' -> {
                tokenEnd = minOf(i + 2, end)
                tokenType = if (at(i + 1) in "nt\\\"{}0") FlangTokens.STRING_ESCAPE else TokenType.BAD_CHARACTER
                return
            }
            '{' -> { tokenEnd = i + 1; tokenType = FlangTokens.INTERP_OPEN; state = 2; return }
        }
        while (i < end && at(i) != '"' && at(i) != '\\' && at(i) != '{') i++
        tokenEnd = i
        tokenType = FlangTokens.STRING
    }

    private fun lexCode() {
        val c = at(tokenStart)
        var i = tokenStart + 1
        val type: IElementType
        when {
            c.isWhitespace() -> {
                while (i < end && at(i).isWhitespace()) i++
                tokenEnd = i
                tokenType = TokenType.WHITE_SPACE
                return
            }
            c == '/' && at(i) == '/' -> {
                while (i < end && at(i) != '\n') i++
                type = FlangTokens.LINE_COMMENT
            }
            c == '/' && at(i) == '*' -> {
                i++
                while (i < end && !(at(i) == '*' && at(i + 1) == '/')) i++
                i = minOf(i + 2, end)
                type = FlangTokens.BLOCK_COMMENT
            }
            c == '"' -> {
                tokenEnd = i
                tokenType = FlangTokens.STRING
                // A quote inside an interpolation cannot occur in valid code; recover by ending the string.
                state = if (state >= 2) 0 else 1
                afterFn = false
                return
            }
            c == '@' && isIdentStart(at(i)) -> {
                while (isIdentPart(at(i))) i++
                type = FlangTokens.BUILTIN
            }
            isIdentStart(c) -> {
                while (isIdentPart(at(i))) i++
                val word = buffer.subSequence(tokenStart, i).toString()
                var j = i
                while (j < end && (at(j) == ' ' || at(j) == '\t')) j++
                type = when {
                    word in FlangTokens.KEYWORDS -> FlangTokens.KEYWORD
                    afterFn -> FlangTokens.FN_DECL
                    at(j) == '(' -> FlangTokens.FN_CALL
                    word[0].isUpperCase() -> FlangTokens.TYPE_IDENT
                    else -> FlangTokens.IDENT
                }
                tokenEnd = i
                tokenType = type
                afterFn = word == "fn"
                return
            }
            c.isDigit() -> {
                while (at(i).isDigit() || at(i) == '_') i++
                if (at(i) == '.' && at(i + 1).isDigit()) {
                    i++
                    while (at(i).isDigit() || at(i) == '_') i++
                }
                type = FlangTokens.NUMBER
            }
            c == '{' -> {
                if (state >= 2) state++
                type = FlangTokens.LBRACE
            }
            c == '}' -> {
                type = when {
                    state == 2 -> { state = 1; FlangTokens.INTERP_CLOSE }
                    state > 2 -> { state--; FlangTokens.RBRACE }
                    else -> FlangTokens.RBRACE
                }
            }
            c == '(' -> type = FlangTokens.LPAREN
            c == ')' -> type = FlangTokens.RPAREN
            c == '[' -> type = FlangTokens.LBRACKET
            c == ']' -> type = FlangTokens.RBRACKET
            c == ',' -> type = FlangTokens.COMMA
            c == ';' -> type = FlangTokens.SEMICOLON
            c == '.' && at(i) != '.' -> type = FlangTokens.DOT
            c in ".:=<>!+-*/%&|_?" -> {
                val two = if (i < end) "$c${at(i)}" else ""
                if (two in TWO_CHAR) i++
                type = FlangTokens.OPERATOR
            }
            else -> type = TokenType.BAD_CHARACTER
        }
        tokenEnd = i
        tokenType = type
        if (type != FlangTokens.LINE_COMMENT && type != FlangTokens.BLOCK_COMMENT) afterFn = false
    }

    private fun isIdentStart(c: Char) = c.isLetter() || c == '_'
    private fun isIdentPart(c: Char) = c.isLetterOrDigit() || c == '_'

    companion object {
        private val TWO_CHAR = setOf("..", "->", "=>", "==", "!=", "<=", ">=", "&&", "||", "+=", "-=", "*=", "/=")
    }
}
