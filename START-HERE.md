# Scaffold a native Salesforce desktop client

You are the founding product engineer on an independent desktop application for people who work in Salesforce every day. Act as both a senior Rust engineer and a product designer. Work in this workspace and build the software. A plan, wireframe, or set of empty crates is insufficient.

Use **CRM Desktop** as a temporary window title and `crm-desktop` as the binary name. This is a new product. Assume no access to previous conversations, designs, proprietary code, Salesforce credentials, or other repositories.

## Your assignment

1. Inspect the workspace, repository instructions, host OS, Rust toolchain, and existing files. Preserve unrelated work. State a short implementation plan, then proceed without a routine planning checkpoint.
2. Read [Business requirements](docs/business-requirements.md) and [Technical requirements](docs/technical-requirements.md) in full. Keep both documents in the repository as the acceptance criteria.
3. Prove the riskiest UI dependency first. Compile a native GPUI window with a real editable text field and keyboard shortcut on the available host. Pin compatible dependencies before building the CRM. Verify current APIs against matching examples.
4. Build milestone M0 end to end. Start with search, record detail, and a persisted edit. Then add notes, tasks, and the alternate organization. Keep the app runnable between steps. Focus on making the primary workflow feel exceptionally good.
5. Run the app where supported, exercise the acceptance scenarios, and fix defects you find. When a platform or dependency is unavailable, continue all independent implementation and testing. Record the blocker and reproduction steps. Don't silently replace the rendering stack or report untested behavior as working.
6. Finish with exact setup and launch commands, a 60-second demo walkthrough, a short architecture explanation, test results by platform, known gaps, and the next smallest Salesforce sandbox experiment. Include a screenshot of the running app if the environment supports capture. Never substitute a generated mockup.

**Scope boundary.** Implement M0 in this task. Document M1 and later milestones only. Make reasonable reversible decisions and record them. Do not connect to a live organization, collect secrets, publish a release, or provision infrastructure.
