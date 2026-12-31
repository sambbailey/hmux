# January 2027: getting to hands-off tickets

Goal: hmux runs tickets day and night with almost no help from the owner by
February 2027. January is a measured trial, not a deadline: if the trial fails,
fix the cause and restart its 7 days, even into February.

Written 31 December 2026. Ticket numbers are the Mac's board.

## Where December ended

3-31 December, from the board's database:

| | Result |
|---|---|
| Tickets merged | 154 |
| No recorded answer, approval or send-back after starting | 76 (49%) |
| Also no planning answers | 68 (44%); 31 of 56 (55%) in the current hmux workspace |
| Agent stopped to ask something | 50 times |
| Agent stopped without finishing | 10 times |
| Merge errors or waits | 40, mostly uncommitted files in the main checkout |
| Checks | 27 passes, 212 skips, mostly because no check command was set |

- Questions are the biggest blocker, then agents and people sharing the main
  checkout.
- Quality is unproven: only 3 check failures were recorded, but checks rarely
  ran. Stops have only been logged since 30 December.
- Almost all of this is hmux building itself. Other workspaces are barely tested.

## The target

For 7 days in a row, across 3 workspaces and both machines:

- at least 90% of tickets go from created to merged without the owner
- nothing waits more than 30 minutes for a reason hmux could fix itself
- nothing merges without passing checks
- no lost work, and no merge that has to be undone

The owner still decides on spending, public releases, deleting data and new
designs.

## Steps

| Dates | Focus | Move on when |
|---|---|---|
| 1-10 | Land T-70, T-49, T-81 and T-82. No agent edits in the main checkout. One hmux install a day. | 3 nights with no avoidable stop |
| 11-17 | Break it on purpose: kill agents, drop the network, restart both machines, simulate a full disk and a usage limit | Each recovers without the owner |
| 18-24 | Add a second workspace, then a third, with check commands. Turn on Proof, which runs the finished work and tests it against the ticket. | 80% hands-off in all three |
| 25-31 | 7-day trial with no new hmux features | The target above is met |

## Daily review

A schedule on the Mac runs each morning at 08:00 from 1 January. Its report
covers the last 24 hours: hands-off rate, every stop and its cause, failed
checks, review send-backs, flaky tests, idle time, disk and usage. It groups
repeat causes and drafts at most 3 fix tickets, so the board does not fill up
with its own maintenance.
