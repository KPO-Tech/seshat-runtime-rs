//! The skill repositories Studio offers to install in one click (14.10d2): a product choice, so it lives in the app,
//! not in the host. The list is the checked one of `SeshatOS`: each repository was read before it was listed, is installed
//! at a commit (a repository that moves under the person, with scripts and instructions the agent follows, is a way
//! in), and brings only the skills chosen from it. Moving a commit is a change made with the new files in front of you.

use seshat_host::{CommandNeed, SkillRepoEntry};

/// The repositories offered, in the order the page shows them by default.
#[must_use]
#[allow(clippy::too_many_lines)] // a list of data: one entry per repository
pub fn entries() -> Vec<SkillRepoEntry> {
    vec![
        SkillRepoEntry::new(
            "remotion-skills",
            "https://github.com/remotion-dev/skills",
            "Make videos in code with Remotion: create, preview and render a project, captions and media.",
        )
        .at("a2824c67f8b4585c294a8101db9f9f0ad3c643f8")
        .category("Video")
        .needs(["Node.js"])
        .skills([
            "remotion-best-practices",
            "remotion-create",
            "remotion-render",
            "remotion-studio",
            "remotion-captions",
            "remotion-multimedia",
            "remotion-markup",
            "remotion-interactivity",
            "remotion-docs",
        ]),
        SkillRepoEntry::new(
            "scientific-agent-skills",
            "https://github.com/K-Dense-AI/scientific-agent-skills",
            "Explore and analyse data: statistics, models, charts, with pandas, polars and scikit-learn.",
        )
        .at("a25cf9ec00e2745d03f8704acf6f6919694ccd9a")
        .category("Data analysis")
        .needs(["Python 3.11+"])
        .python("3.11")
        .python_packages([
            "numpy",
            "pandas",
            "scipy",
            "matplotlib",
            "seaborn",
            "statsmodels",
            "polars",
            "scikit-learn",
        ])
        .skills([
            "exploratory-data-analysis",
            "statistical-analysis",
            "statsmodels",
            "polars",
            "matplotlib",
            "seaborn",
            "scientific-visualization",
            "scikit-learn",
        ]),
        SkillRepoEntry::new(
            "superpowers",
            "https://github.com/obra/superpowers",
            "Ways of working for an agent: brainstorm, plan, execute, debug, test first, review.",
        )
        .at("22f0b463e7a5e579904dd6211a520321035526f7")
        .category("Method")
        .skills([
            "brainstorming",
            "writing-plans",
            "executing-plans",
            "systematic-debugging",
            "test-driven-development",
            "verification-before-completion",
            "requesting-code-review",
            "receiving-code-review",
            "writing-skills",
        ]),
        SkillRepoEntry::new(
            "ppt-master",
            "https://github.com/hugohe3/ppt-master",
            "Build PowerPoint decks from a brief or a document.",
        )
        .at("769547394107870a0c7b5ad8d1c0c75035123aef")
        .category("Presentations")
        .needs(["Python 3.10+"])
        .skills(["ppt-master"]),
        SkillRepoEntry::new(
            "anthropic-skills",
            "https://github.com/anthropics/skills",
            "Write and edit Word documents and PDF files.",
        )
        .at("c82f95bc9d46711013adb11f692bcd915f559ce0")
        .category("Documents")
        .needs(["Python 3.10+", "Node.js"])
        .python_packages(["pypdf", "pdfplumber", "reportlab", "pillow", "lxml", "defusedxml"])
        .command(CommandNeed::new(
            "LibreOffice",
            ["soffice", "libreoffice"],
            "Without it the Word skill cannot check its pages or make a PDF: install LibreOffice, then restart the app.",
        ))
        .skills(["docx", "pdf"]),
        SkillRepoEntry::new(
            "latex-document-skill",
            "https://github.com/ndpvt-web/latex-document-skill",
            "Write LaTeX documents and turn them into PDF.",
        )
        .at("37b2d714d1acfe3657bfa55044866befd2661c4f")
        .category("Documents")
        .needs(["Python 3.10+", "LaTeX"])
        .python_packages(["pypdf", "pillow"])
        .command(CommandNeed::new(
            "LaTeX",
            ["pdflatex", "xelatex"],
            "Without it this skill cannot make a PDF: install TinyTeX, MiKTeX or TeX Live, then restart the app.",
        ))
        .skills(["latex-document-skill"]),
        SkillRepoEntry::new(
            "strix",
            "https://github.com/usestrix/strix",
            "Test the security of an application or an API, find vulnerabilities and fix them.",
        )
        .at("06015506625a78b981ae0b34be40239fc1b389be")
        .category("Security")
        .needs(["Docker"])
        .skills([
            "web-app-penetration-testing",
            "api-security-testing",
            "application-security-testing",
            "owasp-top-10-testing",
            "find-security-vulnerabilities-in-code",
            "fix-security-vulnerabilities-with-strix",
            "penetration-testing-with-strix",
            "ci-security-scanning-with-strix",
            "managed-pentesting-with-strix",
        ]),
        SkillRepoEntry::new(
            "paperasse",
            "https://github.com/romainsimon/paperasse",
            "French paperwork: accounting, tax, audit, notary, building management.",
        )
        .at("4fd0a05702dce66214af15aedcc3e21adf698610")
        .category("Administration (FR)")
        .needs(["Node.js"])
        .skills([
            "comptable",
            "fiscaliste",
            "controleur-fiscal",
            "commissaire-aux-comptes",
            "notaire",
            "syndic",
        ]),
        SkillRepoEntry::new(
            "ui-ux-pro-max-skill",
            "https://github.com/nextlevelbuilder/ui-ux-pro-max-skill",
            "Design interfaces: styles, palettes, typography and layouts for web and mobile.",
        )
        .at("b7d5353e0130feb8c5574ef1251f8a1db1873ccb")
        .category("Design")
        .needs(["Python 3.10+"])
        // Its scripts use only the standard library, but must run with a Python the app controls.
        .python_required()
        .skills(["ui-ux-pro-max"]),
        SkillRepoEntry::new(
            "linkedin-skills",
            "https://github.com/sergebulaev/linkedin-skills",
            "Write and plan LinkedIn posts, comments and replies, and tune a profile.",
        )
        .at("8f8bc4b40a2d5419b2dcf898772b85712cfbdf41")
        .category("Social media")
        .needs(["Python 3.10+"])
        .skills([
            "linkedin-post-writer",
            "linkedin-humanizer",
            "linkedin-comment-drafter",
            "linkedin-reply-handler",
            "linkedin-profile-optimizer",
            "linkedin-content-planner",
            "linkedin-hook-extractor",
            "linkedin-repurposer",
            "linkedin-interviewer",
            "linkedin-engager-analytics",
            "linkedin-employee-advocacy",
            "linkedin-thread-monitor",
        ]),
    ]
}
