# Habits

## Principle

A habit is a sentence of the user saying what Atlas does at given hours, on an event, or both. The points of the day are habits written beforehand, which the user turns on. A follow-up is the short-lived form: something Atlas promised to come back on.

## Rules

- Habits are the words of the user. The points of the day are the only ones written beforehand.
- A habit Atlas cannot work out goes back to the user with what is missing, and does not run.
- A habit does not run outside the hours and dates it was given.
- Times missed while Atlas could not act count for one, and are dropped when no longer worth it.
- When several points of the day are late, only one is told.
- The first reading of a merge request says how things stand: it triggers no habit.
- A script runs by itself only after a trial of that exact script. It reads and tells, and changes nothing.
- A habit whose script keeps failing is stopped, and the user is told why.
- A follow-up has an end. It is looked at one last time there, and dropped early when its channel is archived.

## Business flow

1. The user says what they want and when.
2. Atlas shows what it understood, and a new habit can be undone.
3. When the moment comes, Atlas does it, or wakes only if its script found something to tell.

## Out of scope

- **Waiting to start a piece of work**: done by the conditions of the [tasks](tasks.md).

## Decisions

- **Work is woken by an event, a date or a script, never by a session that waits or polls.** Because a session costs a part of the subscription even when there is nothing to tell.
