# Conversation

## Principle

The user talks to Atlas in one place. The main thread receives every request and opens a channel for each subject; the work, its decisions and its merge requests stay in that channel. The main thread tells what moved, so the channels need not be opened one by one.

## Rules

- The main thread hands work over and never does it. What comes out of a channel is done in that channel.
- A decision is asked on a card, in the thread it belongs to. When what the answer was to start fails, the card is put back to the user.
- Atlas asks one question at a time, with the option it advises.
- News that stops for a decision is told at once. What can wait is gathered in one message, or kept for the next point of the day.
- Atlas does not tell the user what they did themselves, nor the same thing twice.
- Atlas speaks in the first person and gives the conclusion first: what is done, what it changes, what comes next. It names no tool, brick or step.
- The main thread leads to the merge request in Atlas, not to the forge.
- Atlas says it will come back only on something that will wake it, see [habits](habits.md).
- A channel is not archived while one of its agents works, nor deleted while it holds unfinished work or code that is not merged.
- A channel archives itself once its work is merged or once it is quiet; a quiet one with code that is not merged asks first.

## Business flow

1. The user asks for something in the main thread, or writes in a channel.
2. Atlas opens the channel of a new subject, or hands the message to the one it belongs to.
3. The channel settles the need, starts the agents, and asks on cards for what is the user's to choose.
4. The main thread tells what was delivered, with a way to read it.

## Out of scope

- **Conversations between several people**: done by the forge, whose comments are read and answered from a [delivery](deliveries.md).

## Decisions

- **One channel holds one subject until its delivery.** Because its discussion, agents, decisions and merge requests are then read together.
