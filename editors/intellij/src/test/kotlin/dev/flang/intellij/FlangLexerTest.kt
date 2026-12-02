package dev.flang.intellij

import com.intellij.psi.TokenType
import org.junit.Assert.assertEquals
import org.junit.Test

class FlangLexerTest {
    private fun lex(text: String): List<String> {
        val lexer = FlangLexer()
        lexer.start(text, 0, text.length, 0)
        val out = mutableListOf<String>()
        while (lexer.tokenType != null) {
            if (lexer.tokenType != TokenType.WHITE_SPACE) {
                out += "${lexer.tokenType} ${text.substring(lexer.tokenStart, lexer.tokenEnd)}"
            }
            lexer.advance()
        }
        return out
    }

    @Test
    fun interpolationSwitchesBetweenStringAndCode() {
        assertEquals(
            listOf(
                "FN_CALL send", "( (", "STRING \"", "STRING a ", "INTERP_OPEN {", "IDENT x", ". .",
                "FN_CALL get", "( (", ") )", "INTERP_CLOSE }", "STRING_ESCAPE \\n", "STRING \"", ") )",
            ),
            lex("send(\"a {x.get()}\\n\")"),
        )
    }

    @Test
    fun nestedBracesInsideInterpolation() {
        assertEquals(
            listOf("STRING \"", "INTERP_OPEN {", "TYPE_IDENT P", "{ {", "} }", "INTERP_CLOSE }", "STRING \""),
            lex("\"{P {}}\""),
        )
    }

    @Test
    fun declarationsBuiltinsAndComments() {
        assertEquals(
            listOf(
                "KEYWORD fn", "FN_DECL main", "( (", ") )", "OPERATOR ->", "TYPE_IDENT DfNum",
                "LINE_COMMENT // hi", "BUILTIN @import", "NUMBER 1.5", "OPERATOR ..",
            ),
            lex("fn main() -> DfNum // hi\n@import 1.5 .."),
        )
    }

    @Test
    fun restartsAtEveryReportedState() {
        val text = "let s = \"a {b} c\"; // done\nfn f() {}"
        val lexer = FlangLexer()
        lexer.start(text, 0, text.length, 0)
        val full = mutableListOf<Triple<Int, Int, String>>()
        while (lexer.tokenType != null) {
            full += Triple(lexer.tokenStart, lexer.state, lexer.tokenType.toString())
            lexer.advance()
        }
        for ((i, entry) in full.withIndex()) {
            val restarted = FlangLexer()
            restarted.start(text, entry.first, text.length, entry.second)
            val rest = mutableListOf<Triple<Int, Int, String>>()
            while (restarted.tokenType != null) {
                rest += Triple(restarted.tokenStart, restarted.state, restarted.tokenType.toString())
                restarted.advance()
            }
            // Function-name highlighting depends on the previous `fn`, which a restart cannot see.
            val norm = { l: List<Triple<Int, Int, String>> -> l.map { it.copy(third = it.third.replace("FN_DECL", "FN_CALL")) } }
            assertEquals("restart at token $i", norm(full.drop(i)), norm(rest))
        }
    }
}
