# Native client

## Choice

The window is drawn natively, with GPUI. There is no web view and no web version.

## Why

Atlas stays open all day beside the agents, which need the computer. Drawing the window must cost next to nothing when nothing changes.

## What it imposes

- No view embeds a web page or a web view, even for a single screen.
- An animation repaints its window, and so costs energy: it stops when the window is hidden and follows the reduced motion of the system.
- Tauri serves to bundle the application only; nothing of it enters the application.

## Rejected

- **A web view**: it kept the processor and the graphics card busy, and held most of the memory.
