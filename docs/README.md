# Atlas documentation

Atlas is a native desktop application that runs Claude Code agents for one developer, on one computer, from one conversation.

| Page | What it holds |
| --- | --- |
| [project](project.md) | Identity: purpose, role in the system, users, what it is not, vocabulary, app-wide decisions |
| [boundaries](boundaries.md) | What it owns, what it delegates and to whom, how it exchanges, what it never does |
| [domain/conversation](domain/conversation.md) | The main thread, the channels, the cards, and how Atlas speaks |
| [domain/tasks](domain/tasks.md) | What there is to do, the one plan that sorts it, and what may start without the user |
| [domain/workflows](domain/workflows.md) | The agents, the bricks they follow, and the review passes |
| [domain/deliveries](domain/deliveries.md) | The merge requests: risk, approval, merge, feedback, reviews for others, tickets |
| [domain/habits](domain/habits.md) | What Atlas does at given moments, the points of the day, the follow-ups |
| [domain/autonomy](domain/autonomy.md) | What waits for the user's click, who changes a setting, the share of the subscription |
| [architecture/concurrency](architecture/concurrency.md) | One thread runs the daemon, and blocking work leaves it |
| [architecture/native-client](architecture/native-client.md) | The window is drawn natively, without a web view |
| [architecture/outside-text](architecture/outside-text.md) | A text written outside Atlas is digested without tools, then keeps its origin |
| [architecture/session-rights](architecture/session-rights.md) | Each session holds a secret that opens its own routes only |
| [architecture/updates](architecture/updates.md) | Releases keep the format the installed copies read |

The rule for what is written in these pages, and how they change, is in `AGENTS.md`, section "Project documentation".
