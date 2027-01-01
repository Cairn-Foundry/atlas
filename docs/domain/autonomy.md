# Autonomy

## Principle

Atlas takes the obvious next step without asking, within bounds the user sets. What is sensitive waits for a click, and only the user moves the bounds.

## Rules

- Sensitive actions wait for the user: merging or deploying, writing in their name, changing the system, deleting for good, launching a big piece of work. Each one can be allowed in the settings.
- A held action waits without limit. If the user cannot be asked, it does not run.
- Any other failure to reach Atlas never stops an agent.
- A setting that lets Atlas do more changes only by the user's click, even when they asked for it in the conversation. The other changes apply at once and can be undone.
- What Atlas does by itself has its setting.
- Past the share of the subscription the user set, Atlas stops taking tasks, reviews, feedback, digests, habits and follow-ups by itself until the share is back.
- That share does not hold back what the user already asked for: a launch they planned, or an agent a restart interrupted. Those wait only for a free session, or for a limit that is fully spent.
- When the use of the subscription is unknown, it holds nothing back.
- What the user starts on the spot does not wait for a free session.

## Business flow

1. A session is about to do something sensitive, and Atlas holds it.
2. A card says what would be done; the user allows it once, allows it from now on, or refuses.
3. The session goes on with the answer.

## Out of scope

- **Stopping a hostile program**: not done. An action is recognised from what the session says it runs, which protects from mistakes only.

## Decisions

- **The weekly share is lower early in the week and rises as the days pass.** Because what is left early must last the whole week.
- **A held action that cannot be asked about is refused, while every other hook stays silent.** Because a sensitive action may not be taken back, and an agent must not stop for a failure of Atlas.
