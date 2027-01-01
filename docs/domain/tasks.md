# Tasks

## Principle

Tasks hold everything there is to do: what the user writes down, what the agents find on their way, and the issues assigned to the user when they turn that on. Atlas sorts them in one plan, does what it may do alone, and leaves the rest to the user.

## Rules

- Every open task is held by someone: Atlas, a channel, a condition, or the user.
- There is one plan for all the tasks. A place or a date the user gave stands when the plan is made again.
- Atlas starts by itself only what the user asked for, the reports and, when the setting allows it, the fixes.
- An idea of Atlas or of an agent that changes the code waits for the user.
- A task that comes from outside never starts by itself.
- A task may wait only for something Atlas can check. When that can no longer happen, the plan decides again what becomes of the task.
- A task the user put off comes back on its date, or when they say so.
- Atlas keeps one session free for the user, unless only one is allowed in all.
- Atlas stops starting work that opens merge requests once too many are left to review. Reports are not held back.
- A task ends once all the work started for it is merged, or with its channel.
- An issue the user dropped or finished does not come back.

## Business flow

1. Something to do arrives: from the user, from an agent, or from an assigned issue.
2. Atlas sorts it among the others and says what it will do, what waits, and what needs the user.
3. What may start alone starts in the order of the plan; the rest waits for the user's decision.
4. The task runs in a channel until its work is merged or its report is handed over.

## Out of scope

- **Judging the text of an outside issue as an instruction**: never done, see [outside text](../architecture/outside-text.md).
- **The status of the ticket behind a task**: done with the [deliveries](deliveries.md).

## Decisions

- **In doubt, Atlas acts when the step is easy to take back, and asks when it is not.** Because a merge request waits for the user anyway, who can correct it there.
