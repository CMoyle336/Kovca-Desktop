# Business requirements

## Product thesis

Salespeople often keep a spreadsheet, notes app, and a queue of Salesforce tabs open to finish routine updates. Give them one fast, keyboard-friendly workspace for that work. Salesforce remains the system of record once connected. A rep should be able to finish a customer call, record the outcome, and move to the next customer before details slip away.

This is a general-purpose client for Salesforce business users. Start with a sales representative's daily work and design the record interface to extend to other roles. The first release must be useful without AI. Developer tools, org administration, and a separate CRM backend are outside the product.

## People and outcomes

| Person | Job to be done | Success looks like |
| --- | --- | --- |
| Account executive | Update the pipeline between calls | Change a deal, save notes, and schedule the next action in one place |
| Account manager or CSM | Recover customer context quickly | Find contacts, open deals, prior notes, and follow-ups without rebuilding a view |
| Sales manager or RevOps buyer | Improve data quality | Timely, accurate updates in the existing org with fewer shadow spreadsheets |
| Salesforce admin or IT approver | Allow access responsibly | Existing permissions respected, predictable setup, clear data handling and sign-out |

## M0 · Working local prototype

Use synthetic data and clearly label the active demo organization. Everything below must work without a Salesforce account.

| ID | Requirement | Observable result |
| --- | --- | --- |
| B01 | Start the day | Today shows overdue and upcoming tasks and recent deals. Selecting an item opens its related record. Dates stay meaningful on every fresh install. |
| B02 | Find a customer | Search across accounts, contacts, and opportunities from anywhere in the app with Ctrl+K on Windows or Cmd+K on Mac. Show record type and related account where applicable. Arrow keys, Enter, and Escape work. |
| B03 | Keep context | Browse Accounts, Contacts, Opportunities, and Tasks. Open two records in tabs, jump through relationships, then return to the previous selection and scroll position. Protect unsaved changes when navigating or closing. |
| B04 | Update a deal | Edit stage, close date, next step, and an editable custom field from the record. Show amount with currency. Require a valid stage and close date, show field-specific errors, and support cancellation. Refresh the list and detail after a successful save. |
| B05 | Capture the conversation | Add a timestamped note to a deal and display it in the activity history. Retain multiline text and the correct parent. |
| B06 | Schedule and close the loop | Create a linked task with a subject and due date. It appears in Tasks and the related deal. Completing it updates Today and the deal immediately. |
| B07 | Respect org configuration | The same record view renders two different org layouts from fixtures. A restricted field disappears, a read-only field cannot be changed, and each org has its own stage choices. |
| B08 | Preserve trust | Committed edits, notes, and task status survive a restart. Use “Saved locally” in demo mode. A failed write preserves input, gives a recovery action, and never claims success. |

## Signature demo

Seed **Northstar Robotics**, its contact **Maya Chen**, and the opportunity **Northstar Robotics — Expansion**. Include at least one other account with a similar name. Provide realistic amounts, activities, and upcoming tasks.

1. From Today, search for “north” and open the expansion deal using the keyboard. Open Maya in another tab, then return.
2. Change the stage from Discovery to Proposal. Set the next step to “Send revised terms Friday” and set a valid close date. Save.
3. Add the note “Maya approved the scope. Procurement needs revised terms.” Create a linked task “Send revised terms” due tomorrow.
4. Restart the app. Verify the stage, next step, note, and task. Complete the task from Today and verify the deal history.
5. Launch the alternate demo org. Verify its stage options and custom fields differ and no note, task, or edited value leaked from the first org.

## M1 and later

**M1 — Sandbox pilot.** Connect one approved Salesforce sandbox account per session. Start with read-only search and record inspection. Compare what the user can see with Lightning. Then allow one explicit, validated opportunity edit with read-back verification and conflict handling. Provide “Open in Salesforce” for unsupported actions. Prove task and note mapping separately before enabling their writes.

**Later.** Prioritize saved list views, bulk pipeline editing, broader custom object support, an OS-wide shortcut, reminders, and persistent workspaces based on pilot evidence. Evaluate offline writes, multi-org use, reports, and an optional side-by-side AI assistant separately. Keep specialized quoting, approvals, and custom Lightning workflows in Salesforce until supported deliberately.

## Pilot decision

Treat these as proposed targets, not established results. Recruit three API-enabled organizations and five reps per org with admin sponsorship. Use equivalent tasks, alternate the order of tools, and compare against each team's configured Salesforce experience. Time the complete post-call workflow through confirmed save. Count errors and handoffs back to Lightning. Compare a streamlined browser option where practical to isolate the value of a native client.

Continue investment if median task time drops at least 30% without more errors, at least 10 of 15 reps use it on four workdays in week two, and two buyers agree to a paid pilot around $15 per user per month. Record onboarding time and any per-org engineering required. Use consented observation for the pilot. M0 has no telemetry.
