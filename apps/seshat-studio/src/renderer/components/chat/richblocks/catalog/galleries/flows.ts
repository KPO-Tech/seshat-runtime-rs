import type { Gallery } from './types'

export const FLOWS: Gallery = {
  id: 'flows',
  title: 'Flows and journeys',
  description: 'Workflows with the state of each step, decisions with Yes and No branches, layers, timelines, cards and lists of links.',
  tone: 'green',
  icon: 'workflow',
  examples: [
    {
      title: 'A workflow in progress',
      about: 'Four steps, each with its state: done, running, to do.',
      code: `root = Architecture([plan, search, analyse, report], [f1, f2, f3], "Research workflow")
plan = Item("Define the question", "target", "Scope, sources, criteria", true, "green", null, "done")
search = Item("Literature search", "search", "Papers and reports", true, "green", null, "done")
analyse = Item("Scientific analysis", "brain", "Compare the methods", true, "blue", null, "running")
report = Item("Report", "document", "Write the synthesis", true, "neutral", null, "todo")
f1 = Flow("plan", "search")
f2 = Flow("search", "analyse")
f3 = Flow("analyse", "report")`
    },
    {
      title: 'A pipeline that failed',
      about: 'Stages side by side: one failed, the next waits.',
      code: `root = Architecture([build, test, deploy], [f1, f2], "Release pipeline", "row")
build = Item("Build", "package", "Compile and bundle", true, "green", "pill", "done")
test = Item("Tests", "bug", "12 of 340 failed", true, "red", "pill", "failed")
deploy = Item("Deploy", "rocket", "Waits for the tests", true, "neutral", "pill", "todo")
f1 = Flow("build", "test", null, false, "block")
f2 = Flow("test", "deploy", null, false, "dashed")`
    },
    {
      title: 'Test, fix, retest',
      about: 'A question with its Yes and No branches in two colours.',
      code: `root = Architecture([run, bugs, branches], [f1, f2, f3], "Test loop")
run = Item("Run the tests", "play", null, true)
bugs = Item("Bugs found?", null, null, false, "orange", "decision")
branches = Panel([fix, ok], null, null, null, false, "row")
fix = Item("Fix the code", "tools", "Then test again", true, "orange")
ok = Item("Test report", "document", "Application validated", true, "green")
f1 = Flow("run", "bugs")
f2 = Flow("bugs", "fix", "Yes", false, null, "orange")
f3 = Flow("bugs", "ok", "No", false, null, "green")`
    },
    {
      title: 'Which kind of failure?',
      about: 'One decision, several verdicts, each in its colour.',
      code: `root = Architecture([fail, repro, verdicts], [f1, f2, f3, f4], "Four verdicts, four courses of action")
fail = Item("A run fails", "play", "Output, exit code, trace", true)
repro = Item("Is the gap reproducible?", null, null, false, "orange", "decision")
verdicts = Panel([real, flaky, env], null, null, null, false, "row")
real = Item("Real bug", "bug", "Expected, got, stable gap", true, "red")
flaky = Item("Unstable", "alarm", "Time, order, network", true, "orange")
env = Item("Environment", "settings", "Binary, port, rights", true, "yellow")
f1 = Flow("fail", "repro")
f2 = Flow("repro", "real", "yes, deterministic", false, null, "red")
f3 = Flow("repro", "flaky", "sometimes", false, null, "orange")
f4 = Flow("repro", "env", "outside the code", false, null, "yellow")`
    },
    {
      title: 'The layers of a platform',
      about: 'A framed poster in three layers, with arrows both ways.',
      code: `root = Architecture([top, middle, base], [f1, f2], "Platform layers", "column", true)
top = Panel([shell, assistant, apps], "Experience", "orange", "monitor", false, "row")
shell = Item("Shell", "layout", "Desktop, dock, windows", true)
assistant = Item("Assistant", "ai", "Voice, text, orchestration", true)
apps = Item("Applications", "components", "Native and partner apps", true)
middle = Panel([sdk, bus], "Contract", "violet", "plugin", false, "row")
sdk = Item("SDK", "code", "Typed actions", true)
bus = Item("Event bus", "workflow", "Events between apps", true)
base = Panel([daemon, bridge], "Core", "blue", "database", false, "row")
daemon = Item("Daemon", "cpu", "Identity, memory, permissions", true)
bridge = Item("System bridge", "terminal", "Files, processes, accessibility", true)
f1 = Flow("top", "middle", null, true)
f2 = Flow("middle", "base", null, true)`
    },
    {
      title: 'Generations of a product',
      about: 'A timeline of five steps, each in its own colour.',
      code: `root = Timeline([g1, g2, g3, g4, g5])
g1 = TimelineItem("Agentic workspace", "Generation 1", "An app with an assistant, agents and shared services.", "blue")
g2 = TimelineItem("Agentic desktop", "Generation 2", "A full-screen desktop that controls the PC.", "violet")
g3 = TimelineItem("Desktop environment", "Generation 3", "A real Linux desktop, in place of GNOME or KDE.", "orange")
g4 = TimelineItem("Enterprise", "Generation 4", "A secure Linux distribution companies can manage.", "green")
g5 = TimelineItem("Ecosystem", "Generation 5", "A mainstream distribution with a store and partner apps.", "teal")`
    },
    {
      title: 'Workspaces as cards',
      about: 'Four cards, each with an icon, a tone and its tools.',
      code: `root = Grid([dev, science, data, business], 2)
dev = Card([Markdown("Development and QA agents."), Badge("VS Code, terminal, GitHub", "info")], "Software engineering", "green", "code")
science = Card([Markdown("Documents, papers and scientific agents."), Badge("Knowledge, notebooks", "info")], "Scientific research", "blue", "book")
data = Card([Markdown("Datasets, models and experiments."), Badge("Code, files, monitor", "info")], "Data science", "violet", "chart")
business = Card([Markdown("Reports, finance and management tasks."), Badge("Studio, spreadsheets", "info")], "Business", "orange", "shop")`
    },
    {
      title: 'Projects to study',
      about: 'A list of sources, each with a link and a note.',
      code: `root = Stack([intro, sources])
intro = Heading("Open source projects to study", 3)
sources = SourceList([Source("OSWorld", "https://os-world.github.io", null, "Benchmark of agents on real computer tasks.", "os-world.github.io"), Source("Agent-S", "https://github.com/simular-ai/Agent-S", null, "Agents that use graphical interfaces.", "github.com"), Source("Enigo", "https://github.com/enigo-rs/enigo", null, "Rust library that simulates mouse and keyboard input.", "github.com")])`
    }
  ]
}
