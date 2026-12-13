// Worked examples given to the model. A test checks each one: it must parse with no error and use only components the model is taught.
export const PROMPT_EXAMPLES: string[] = [
  `root = Stack([title, kpis, table, note])
title = Heading("Terminal agents compared", 2)
kpis = MetricRow([m1, m2])
m1 = Metric("Tools compared", 5)
m2 = Metric("With a native sandbox", 3, "+1", "up")
table = Table([Col("Tool"), Col("Sandbox"), Col("Memory")], rows)
rows = [["Claude Code", Badge("yes", "success"), "CLAUDE.md"], ["Aider", Badge("no", "danger"), "chat history"]]
note = Callout("warning", "Not documented", "OpenCode does not document its internal database schema.")`,
  `root = Steps([s1, s2, s3])
s1 = Step("Install the runtime", "Run the installer, then restart the terminal.", "done")
s2 = Step("Add a provider key", "Open Settings, then Providers.", "doing")
s3 = Step("Send a first message")`,
  `root = Card([summary, plan], "Migration status", "info")
summary = MetricRow([Metric("Tables moved", 14, "+3", "up", "this week"), Metric("Left", 6)])
plan = Section("Next", [Steps([Step("Move the audit tables", null, "doing"), Step("Switch the reads", null, "todo")])])`,
  `root = Architecture([clients, runtime, storage], [f1, f2, f3], "Local app")
clients = Panel([ui, docs], "Inputs", "violet", "monitor", false, "row")
ui = Item("Desktop UI", "monitor", "React", true)
docs = Item("Documents", "files", "PDF, DOCX", true)
runtime = Panel([api, jobs, agents], "Runtime", "orange", "si:go", false, "row")
api = Item("HTTP API", "api", "Commands, streaming", true)
jobs = Item("Jobs", "workflow", "Indexing", true)
agents = Item("Agents", "ai", "LLM, tools", true)
storage = Panel([sql, olap], "Storage", "blue", "database", true, "row")
sql = Item("SQLite", "si:sqlite", "Transactions", true)
olap = Item("DuckDB", "si:duckdb", "Analytics", true)
f1 = Flow("ui", "api", null, true)
f2 = Flow("docs", "jobs", "ingest")
f3 = Flow("api", "sql")`,
  `root = Table([Col("Tool"), install, writes], rows, "Three engines compared", false, true)
install = ColGroup("Install", [Col("Size (MB)", "number"), Col("Setup")])
writes = ColGroup("Writes", [Col("Concurrent"), Col("Mode")], "violet")
rows = [Row(["Embedded"], "blue", "section"), ["SQLite", 1, "None", Cell("one writer", "warning"), "WAL"], ["DuckDB", 30, "None", Cell("one writer", "warning"), "Columnar"], Row(["Server"], "blue", "section"), ["PostgreSQL", 300, "Installer", Cell("many writers", "success", true), "MVCC"], Row(["Smallest", "SQLite"], null, "total")]`,
  `root = Stack([intro, plot, curve])
intro = Heading("f(x) = x^3 - 3x + 1 and its derivative", 3)
plot = Plot([f, slope, extremum1, extremum2, axis], -3, 3, null, null, "f and f'", "x", "y")
f = Curve("x^3 - 3x + 1", "f(x)", "blue")
slope = Curve("3x^2 - 3", "f'(x)", "orange", true)
extremum1 = Dot(-1, 3, "local maximum (-1, 3)", "red")
extremum2 = Dot(1, -1, "local minimum (1, -1)", "red")
axis = HLine(0)
curve = Plot([Curve("x^3 - 3x + 1", "f(x)"), Shade("x^3 - 3x + 1", -2, 2, "area under f")], -3, 3, null, null, "Integral from -2 to 2")`,
  `root = Stack([loss, matrix, errors])
loss = LineChart(["1", "2", "3", "4", "5"], [Series("train", [0.92, 0.55, 0.38, 0.29, 0.24]), Series("validation", [0.95, 0.63, 0.47, 0.42, 0.41])], null, "Loss per epoch", "epoch", "loss")
matrix = Heatmap(["cat", "dog", "bird"], ["cat", "dog", "bird"], [[48, 2, 0], [5, 41, 4], [1, 3, 46]], "Confusion matrix", "blue", 0)
errors = Histogram([-0.4, -0.2, -0.1, 0, 0.05, 0.1, 0.15, 0.3, 0.45, 0.9], 5, "Residuals", "error")`,
  `root = Card([intro, graph, a, b, c, d, eq], "Sine wave explorer")
intro = Markdown("Move the sliders to see how each parameter changes the sine wave.")
graph = Plot([Curve("a*sin(b*x + c) + d", "a sin(bx + c) + d", "blue"), Curve("cos(x)", "cos(x)", "green", true), HLine(0)], -10, 10, -4, 4, null, "x", "y")
a = Slider("a", -3, 3, 1, 0.1, "Amplitude (a)")
b = Slider("b", 0.2, 4, 1, 0.1, "Frequency (b)")
c = Slider("c", -3.14, 3.14, 0, 0.1, "Phase (c)")
d = Slider("d", -3, 3, 0, 0.1, "Vertical shift (d)")
eq = Live("Current equation: $f(x) = {{a}}\\\\sin({{b}}x + {{c}}) + {{d}}$, period {{2*pi/b}}")`,
  `root = Stack([quiz, cards])
quiz = Quiz([Question("Which keyword starts a goroutine?", ["go", "async"], 0, "go f() runs f concurrently."), Question("A write to a nil map...", ["creates the key", "panics"], 1)], "Go basics", "Quiz: {{score}}/{{total}}. Missed:\\n{{missed}}\\nExplain.")
cards = Flashcards([Flash("goroutine", "A light thread."), Flash("channel", "A typed pipe.")], "Vocabulary", "{{known}}/{{total}} known. Review: {{again}}.")`,
  `root = Stack([site, colours])
site = Browser([nav, hero, feats, plans, foot], "https://seshat.app", "#ffffff", "sans", "md")
nav = Nav("Seshat", ["Product", "Pricing"], "Download", "orange")
hero = Hero("Your agents, on your machine", "Chat, projects and tools that stay local.", "Get started", "See the docs", "#f97316 > #ec4899")
feats = Features([Feature("Local first", "Your files stay here.", "lock", "orange"), Feature("Any model", "Bring your own.", "ai", "blue")], 2)
plans = Plans([Plan("Free", "0", ["Local chat"], "Start", "slate"), Plan("Team", "12 EUR", ["Shared knowledge"], "Try it", "orange", true)])
foot = Footer("2026 Seshat", ["Privacy", "Terms"])
colours = Palette([Swatch("orange", "Orange"), Swatch("#f97316 > #ec4899", "Sunset"), Swatch("hsl(221, 83%, 53%)", "Blue")], "Colours")`,
  `root = Browser([app], "https://app.seshat.dev", "#ffffff")
app = Shell([SideItem("Overview", "dashboard"), SideItem("Projects", "folder")], [row, trend], "Seshat", "#f97316")
row = Grid([Kpi("Projects", "24", "+12%", "orange"), Kpi("Open bugs", "7", "-3%", "red")], 2)
trend = Tile([Spark([4, 6, 5, 8, 11, 14], "orange"), DataRows(["Project", "Status"], [["Website", "On track"], ["Docs", "Done"]])], "Activity")`,
  `root = Stack([plan, exercise])
plan = SegmentBar([Segment("Discover 2 words", 2, "blue"), Segment("Write 100 to 150 words", 8, "green"), Segment("Correct and rewrite", 5, "orange")], "min", "A session of 15 minutes")
exercise = Form([topic, essay, count], send, "Day 1: argue")
topic = Markdown("**Subject:** is discipline more important than motivation? Write 100 to 150 words: your opinion, two arguments, a conclusion.")
essay = TextArea("essay", "In my opinion, discipline plays an essential part because...", 7)
count = Counter("essay", "words", 100, 150)
send = Submit("Correct my text", "Here is my text of the day. Correct it like a teacher: a mark out of 20, the mistakes explained, then ask me to rewrite the weak passages.\\n\\n{{essay}}")`,
  `root = Stack([score, advice, mail])
score = Card([bar, grades], "Mark of the day: 11.5 / 20", "orange")
bar = ProgressBar(11.5, 20)
grades = Table([Col("Criterion"), Col("Mark", "text", "right")], [["Ideas", "4/5"], ["Organisation", "2/5"], ["Grammar and spelling", "2.5/5"], ["Vocabulary and style", "3/5"]])
advice = Callout("info", "To work on", "The construction of sentences and the agreement of words.")
mail = Draft("Dear Sir or Madam,\\n\\nI am writing to give notice that I will leave the flat on 31 December.\\n\\nYours faithfully", "Notice of departure", "agency@example.com")`,
  `root = Hive([[a], [b, c], [d], [e, f], [g]], "The role of architecture", "Strategy", "Operating model")
a = Hex("Vision", "#1e3a8a")
b = Hex("Outcomes", "#1e3a8a")
c = Hex("Value", "#1e3a8a")
d = Hex("Capabilities", "#1e3a8a")
e = Hex("Ecosystem", "#1e3a8a")
f = Hex("Architecture", "#f97316")
g = Hex("Delivery", "#1e3a8a")`,
  `root = Stack([intro, line])
intro = Heading("Generations of the product", 3)
line = Timeline([TimelineItem("Agentic workspace", "Generation 1", "An app with an assistant, agents and shared services.", "blue"), TimelineItem("Agentic desktop", "Generation 2", "A full-screen desktop that controls the PC.", "violet"), TimelineItem("Desktop environment", "Generation 3", "A real Linux desktop, in place of GNOME or KDE.", "orange"), TimelineItem("Enterprise", "Generation 4", "A secure Linux distribution that companies can manage.", "green")])`,
  `root = Grid([dev, science, data, business], 2)
dev = Card([Markdown("Development and QA agents."), Badge("VS Code, terminal, GitHub", "info")], "Software engineering", "green", "code")
science = Card([Markdown("Documents, papers and scientific agents."), Badge("Knowledge, notebooks", "info")], "Scientific research", "blue", "book")
data = Card([Markdown("Datasets, models and experiments."), Badge("Code, files, monitor", "info")], "Data science", "violet", "chart")
business = Card([Markdown("Reports, finance and management tasks."), Badge("Studio, spreadsheets", "info")], "Business", "orange", "shop")`,
  `root = Architecture([search, analyse, report], [Flow("search", "analyse"), Flow("analyse", "report")], "Research workflow")
search = Item("Literature search", "search", "Papers and reports", true, "green", null, "done")
analyse = Item("Scientific analysis", "brain", "Compare the methods", true, "blue", null, "running")
report = Item("Report", "document", "Write the synthesis", true, "neutral", null, "todo")`,
  `root = Architecture([run, bugs, branches], [Flow("run", "bugs"), Flow("bugs", "fix", "Yes", false, null, "orange"), Flow("bugs", "ok", "No", false, null, "green")], "Test loop")
run = Item("Run the tests", "play", null, true)
bugs = Item("Bugs found?", null, null, false, "orange", "decision")
branches = Panel([fix, ok], null, null, null, false, "row")
fix = Item("Fix the code", "tools", "Then test again", true, "orange")
ok = Item("Test report", "document", "Application validated", true, "green")`,
  `root = Architecture([top, middle, base], [Flow("top", "middle", null, true), Flow("middle", "base", null, true)], "Platform layers", "column", true)
top = Panel([shell, assistant], "Experience", "orange", "monitor", false, "row")
shell = Item("Shell", "layout", "Desktop, dock, windows", true)
assistant = Item("Assistant", "ai", "Voice, text, orchestration", true)
middle = Panel([apps, partner], "Applications", "violet", "app", false, "row")
apps = Item("Native apps", "components", "SDK", true)
partner = Item("Partner apps", "plugin", "SDK and API", true)
base = Panel([daemon, bridge], "Core", "blue", "database", false, "row")
daemon = Item("Daemon", "cpu", "Identity, memory, permissions", true)
bridge = Item("System bridge", "terminal", "Files, processes, accessibility", true)`,
  `root = Stack([intro, sources])
intro = Heading("Open source projects to study", 3)
sources = SourceList([Source("OSWorld", "https://os-world.github.io", null, "Benchmark of agents on real computer tasks: a base for your own test scenarios.", "os-world.github.io"), Source("Agent-S", "https://github.com/simular-ai/Agent-S", null, "Agents that use graphical interfaces: planning and understanding screens.", "github.com"), Source("Enigo", "https://github.com/enigo-rs/enigo", null, "Rust library that simulates mouse and keyboard input.", "github.com")])`
]

/** A name for each example, in the order of PROMPT_EXAMPLES: what the gallery shows over it. */
export const EXAMPLE_TITLES: string[] = [
  'A report: figures, a table and a note',
  'Step by step',
  'A status card with its plan',
  'The architecture of a local app',
  'A comparison table',
  'A function, its derivative and its area',
  'Machine learning: loss, matrix and residuals',
  'A sine wave to explore',
  'A quiz and flashcards',
  'A site sketch with its palette',
  'A dashboard sketch',
  'A writing exercise',
  'A score, advice and an email draft',
  'A honeycomb diagram',
  'A timeline of generations',
  'Cards of workspaces',
  'A workflow with the status of each step',
  'A decision with Yes and No branches',
  'The layers of a platform',
  'A list of projects with their links'
]
