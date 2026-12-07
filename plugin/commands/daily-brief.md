---
description: Morning briefing from Calendar, Reminders, unread Mail and recent Notes (read-only)
---

Give me my daily briefing with MacFly. Call `context_daily_brief` and summarize it:

- today's and tomorrow's events, with times and anything that needs preparation
- reminders that are due or overdue
- unread mail that looks like it needs an answer (ignore automated notifications and newsletters, mention how many there are)
- notes changed recently that relate to the events above

Read-only: do not change anything. If something should be done (a draft reply, a reminder), offer it as a plan with `plan_create` and wait for my approval in the terminal.
