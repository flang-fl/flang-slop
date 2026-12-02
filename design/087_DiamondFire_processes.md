# Question

How does a flang program start code that runs alongside the code that started it, which DiamondFire calls a *process*?

DiamondFire removed its per-player loop event. The replacement is to start a process when a player joins, and loop inside it with `Repeat: Forever` and `Control: Wait`. Games need this for anything periodic, such as a swimming loop or an oxygen counter.

Facts about the target (action dump and Hypercube source):

- A process is its own code line (`PROCESS` block with a name) and is started by a `Start Process` block. The starter continues immediately; a `Wait` inside the process does not delay it.
- Start Process tags: *Target Mode* (`With current targets`, `With current selection`, `With no targets`, `For each in selection`) and *Local Variables* (`Don't copy`, `Copy`, `Share`).
- A process line declares parameters like a function, and the Start Process block's chest supplies the arguments (Hypercube `LineVariableContainer.addFromSet`). A variable passed as an argument arrives as a *reference* to the caller's variable, not a copy.
- *Local Variables* concerns the thread's `local`-scope variables (`Copy` clones them), not line variables. (The first implementation handed arguments over through line variables with `Copy`; the in-game self-test of 2026-12-02 showed the process did not receive them.)
- A started process runs immediately, until its first `Wait`, before the starter continues (`EventExecutor.executeSpecialEvent`).
- There is no block that stops another process. A process ends when its code finishes or reaches `Control: End`, so a loop must check a condition itself (for example, whether the player is still on the plot).

flang already compiles `while` loops and `df.wait` (Repeat Forever with a condition, Control Wait). What is missing is a way to run a function as a process.

# Research

- [Hoare, *Communicating Sequential Processes* (CACM, 1978)](https://doi.org/10.1145/359576.359585) — processes as a program structure, communicating by explicit messages rather than shared state.
- [Go specification: Go statements](https://go.dev/ref/spec#Go_statements) — `go f(x)` evaluates the arguments in the caller, then runs the call independently; the caller does not wait.
- [Armstrong, *Making reliable distributed systems in the presence of software errors* (PhD thesis, 2003)](https://erlang.org/download/armstrong_thesis_2003.pdf) — Erlang's `spawn`: cheap processes started by an explicit library call, which a process ends by returning.
- [Smith, *Notes on structured concurrency, or: Go statement considered harmful* (2018)](https://vorpus.org/blog/notes-on-structured-concurrency-or-go-statement-considered-harmful/) — the argument that started tasks should be owned by a scope that waits for them; DF cannot wait for or stop a process, so this constrains what flang can promise.
- [de Moura and Ierusalimschy, *Revisiting Coroutines* (TOPLAS, 2009)](https://doi.org/10.1145/1462166.1462167) — coroutines as an alternative model for "code that pauses"; DF's `Wait` behaves like a yield to the scheduler.
- [Question 058](058_Concurrency_model.md) — the language-wide concurrency model, still open; [Question 081](081_DiamondFire_multiple_handlers_per_event.md) — how several flang handlers share one DF event line; [Question 079](079_Inline_functions.md) — which functions become their own DF lines.

# Answers

## A. A standard-library call: `df.spawn(f, args...)`

An ordinary function becomes a process line when something spawns it. The caller evaluates the arguments and passes them in the Start Process chest; the process copies them into its own variables before anything else, so later changes to the caller's variables do not reach it. The process keeps the caller's targets, so the event player stays the default player.

```flang
fn swim_loop(p: df.Player) {
    while p.is_on_plot() {
        if p.is_swimming() && p.is_sneaking() { p.launch_forward(oxygen_power(p)); }
        df.wait(2);
    }
}

fn on_join(e: df.Join) {
    df.spawn(swim_loop, e.player());
}
```

## B. A declaration kind: `process fn`

Calling a `process fn` starts it; the declaration says it always runs as a process.

```flang
process fn swim_loop(p: df.Player) { ... }

fn on_join(e: df.Join) { swim_loop(e.player()); }   // returns immediately
```

The call site looks like an ordinary call, so the reader must know the declaration to see that it does not wait.

## C. A keyword at the call site: `spawn f(args)`

Like Go's `go` statement: any call can be started as a process, and the keyword makes it visible where it happens. This commits the language-wide concurrency model (Question 058) to a spawn primitive on every target.

```flang
fn on_join(e: df.Join) { spawn swim_loop(e.player()); }
```

## D. Processes registered in `build`, started by handle

The build entry registers process functions, as it registers event handlers (`plot.process(swim_loop)`), and code starts them through the returned handle. Every process line in the output is listed in one place.

All of A–D can expose the Start Process tags later (for example, starting once per selected player).

# Selected answer

A. A standard-library call, provisionally `df.spawn(f, args...)`, runs an ordinary function as a DiamondFire process. The caller evaluates the arguments and continues without waiting; the process keeps the caller's targets. How arguments are handed over and which Start Process tags are exposed are implementation choices that remain open.
