# Atlas

## Purpose

A developer who runs several Claude Code agents spends the day opening sessions, relaunching them and remembering what each one waits for. Atlas takes that over: the developer talks in one conversation, and Atlas finds, sorts, starts and follows the work. It comes back with decisions to make and merge requests to read.

## Role in the system

Atlas stands between the developer, Claude Code, the forges and the ticket tools. It receives requests and assigned work, has Claude Code sessions do that work, and hands merge requests to the forge. It runs on the developer's computer, with the accounts the developer already has.

## Users

- **The developer**: asks, decides, reads and merges without having to open a session
- **The agents**: receive one step at a time with what they need to know, and hand over its result

## What it is not

- **A team server**: it serves one person on one computer.
- **A web application**: there is no web version.
- **A sandbox**: holding sensitive actions protects from mistakes, not from a hostile program.

## Vocabulary

| Term | Meaning |
| --- | --- |
| Main thread | The conversation where the user asks for anything |
| Channel | The conversation of one subject, from the idea to its delivery |
| Card | A decision asked of the user, or a result to take, shown in a thread |
| Task | Something to do, whoever wrote it down |
| Plan | The one order of all the open tasks, not the plan an agent writes for its own work |
| Agent | One piece of work followed through its workflow, which may take several Claude Code sessions |
| Brick | One reusable kind of step: what it asks, what it hands over, which model runs it |
| Workflow | The bricks an agent goes through, in order |
| Delivery | A merge request to read in Atlas, from an agent or from someone else |
| Habit | A sentence of the user saying what to do at given moments |
| Point of the day | A habit written beforehand that tells where things stand |
| Orchestrator | In the code, the sessions that hold the conversations, as opposed to those of the agents |
| Origin | The mark of a channel whose subject was written outside Atlas |

## Decisions

- **Atlas runs the Claude Code command on the user's subscription, never an API key.** Because developers already pay for a subscription and work with that command.
- **The daemon outlives the window.** Because closing the window must not stop the agents at work.
- **The user never has to open a session.** Because what they decide, read, try or merge has its place in Atlas; the terminal of an agent stays available, never required.
