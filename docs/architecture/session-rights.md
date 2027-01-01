# Session rights

## Choice

The daemon answers only this computer, and asks every caller for a secret. The window holds the user's secret; each agent, the conversations and each run of a script hold a secret of their own, which opens their own routes only.

## Why

A session runs commands and reads texts it does not control. With the user's secret, one that was misled could answer a card, change a setting or act as another agent. A web page open in a browser can also reach a local port.

## What it imposes

- The user's secret is never handed to a session, a hook or a script, in a file, a variable or an argument.
- A new kind of session or script gets a secret of its own, limited to what it calls.
- A new route keeps the checks of host, origin and secret. Only the health check asks for no secret.
- No part of Atlas is a web page: a request that carries an origin is refused, and the secret is never read in an address.
- A route that decides in the user's name opens to the user's secret only.
- No tool given to a session approves or merges a merge request, or widens a right without a card.
- The token of a forge is never sent to the window, nor to a host it was not given for.

## Rejected

None.
