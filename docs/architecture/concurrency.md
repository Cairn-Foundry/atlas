# Concurrency

## Choice

One thread runs the whole daemon. Work that blocks leaves that thread and hands its result back.

## Why

Between two awaits, nothing else touches an agent or the registry. The service relies on it everywhere to read a state, decide and write without a transaction around the decision. Several threads would break that silently, in code that looks correct.

## What it imposes

- The daemon never moves to a runtime with several threads.
- Git, the file system when it may be slow, and network calls that block run off the thread.
- What was read before an await is read again after it when the decision depends on it.
- Two passes that must not overlap across an await hold an explicit guard.
- Terminals are read on threads of their own, which hand their output over without touching the registry.

## Rejected

None.
