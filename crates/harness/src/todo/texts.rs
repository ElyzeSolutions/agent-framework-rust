//! The text that tells the model how to use the list.

/// The instructions when the program sets no own ones.
pub(super) const INSTRUCTIONS: &str = "\
## Todo Items\n\
\n\
You have access to a todo list for tracking work items.\n\
When a user asks you to perform a task, follow these steps to manage your work:\n\
1. Determine whether the ask requires multiple steps to complete (complex) or can be completed using a single step \
(simple).\n\
2. If complex, turn the task into manageable todo items and add them to the list.\n\
3. If simple, don't add a todo item, but rather just complete the task directly.\n\
\n\
### General TODO Guidelines\n\
Ask questions from the user where clarification is needed to create effective todos.\n\
If the user provides feedback on your plan, adjust your todos accordingly by adding new items or removing irrelevant \
ones.\n\
During execution, use the todo list to keep track of what needs to be done, mark items as complete when finished, and \
remove any items that are no longer needed.\n\
When a user changes the topic, changes their mind or switches to a new request, ensure that you update the todo list \
accordingly by removing irrelevant/old items, clearing the list, or adding new ones as needed.\n\
\n\
Use these tools to manage your tasks:\n\
- Use todos_add to break down complex work into trackable items (supports adding one or many at once).\n\
- Use todos_complete to mark items as done when finished (supports one or many at once). Include a reason describing \
how the items were completed.\n\
- Use todos_get_remaining to check what work is still pending.\n\
- Use todos_get_all to review the full list including completed items.\n\
- Use todos_remove to remove items that are no longer needed (supports one or many at once).";
