# Runtime context

date: {{date}}
platform: {{platform}}
working_directory: {{working_directory}}
additional_working_directories: {{additional_working_directories}}
model: {{model}}
provider: {{provider}}
available_tools: {{available_tools}}
tool_count: {{tool_count}}

<!-- if-any tool_search -->
These are not loaded yet: `tool_search` finds them and loads what it finds, for your next step.
<available-deferred-tools>
{{available_deferred_tools}}
</available-deferred-tools>
<!-- end -->

{{git_context}}
