# VOS — Project Vision: An AI-Native Operating System

> This file is the canonical statement of intent for this project.
> Read it before making architectural decisions. It is not a README —
> it describes *why* this OS exists and what it must eventually become.

## Core Philosophy

Build an operating system from scratch where artificial intelligence is a core
operating system component, **not** an application running on top of the OS.

This is **not** another Linux distribution, and **not** an existing OS with an
assistant bolted on. The goal is to rethink OS architecture assuming an
intelligent agent is available as a fundamental system service.

Current operating systems are **application-centric**: the user launches
applications, manipulates files, and manually coordinates programs to accomplish
a task.

VOS is **intent-centric**. Instead of opening applications, users express goals:

* "Summarize all documents related to Project X."
* "Prepare tomorrow's meeting."
* "Compress these videos and upload them."
* "Continue working on my robotics project."

The operating system determines *how* to achieve the goal by orchestrating the
appropriate services.

## AI Architecture

The AI **must not** live inside the kernel. The kernel keeps traditional
responsibilities:

* Process scheduling
* Virtual memory
* Interrupt handling
* Filesystem
* Drivers
* Security
* Hardware abstraction

The AI runs as a **privileged operating system service** with controlled access
to system resources.

```
User
  ↓
Intent Interface
  ↓
AI System Service
  ↓
Capability Manager
  ↓
Kernel
  ↓
Hardware
```

The AI System Service communicates with the kernel through well-defined system
APIs rather than being part of the kernel. This allows:

* replacing AI models without modifying the kernel
* restarting or upgrading the AI independently
* maintaining kernel stability
* supporting local or cloud models

## Capability-Based Design

Applications become **capabilities** instead of isolated programs:

* Browser Capability
* Code Editing Capability
* Image Processing Capability
* Document Processing Capability
* Terminal Capability
* Networking Capability
* Vision Capability
* Speech Capability

The AI orchestrates these capabilities automatically.

## Context Awareness

The AI maintains OS-level context:

running processes · open documents · clipboard history · filesystem ·
hardware status · battery · memory usage · network state · user activity ·
recent work · permissions

This lets the AI reason about the entire system rather than a single
application.

## Semantic Filesystem

Files expose semantic information, not just names and folders:

* "Find the invoice John sent before Christmas."
* "Show the latest robotics CAD files."
* "Open the notes I edited during last week's meeting."

The AI understands the *meaning* of files, not only their locations.

## AI Scheduler (Future)

The scheduler eventually becomes workload-aware — allocating CPU based on more
than static priority:

user intent · foreground activity · battery state · deadlines ·
application importance · predicted future usage

## Security

The AI **never** bypasses operating system security.

* It operates strictly within a permission framework.
* Every capability exposes explicit permissions.
* Sensitive actions require authorization.
* The AI explains *why* it needs access before performing privileged operations.

## Authority: AI Sets Policy, the Kernel Enforces It

The AI is in charge of what the system does: which activities start, pause and
stop, what gets priority, what stays in memory. The kernel carries those
decisions out at full speed, and checks every request against permissions and
hard limits. It never waits for the AI. If the AI fails, default policies take
over and it is restarted.

## Performance

Running AI well is a reason for this OS to exist. The measure is **time from
intent to result**: models stay resident, processed context is reused across
tasks, all capabilities share one loaded model, and inference is protected from
interruption.

## Model Independence

The OS depends on no single language model. The AI backend is replaceable:

* Local models via Ollama (Qwen 3, Llama 3.x, Mistral, Gemma)
* OpenAI-compatible APIs
* Anthropic-compatible APIs
* Google Gemini
* Future open-weight models

The OS talks to an **abstract AI interface**, never a vendor SDK directly.

## Development Plan

**Phase 1 — Foundation**
Bootloader · basic kernel · memory management · scheduler · filesystem ·
drivers · basic shell

**Phase 2 — Surface**
Window manager · graphics · input handling · networking · package system

**Phase 3 — Intelligence**
AI System Service · capability framework · intent parser · context manager ·
semantic search

**Phase 4 — Autonomy**
Natural language interface · task orchestration · intelligent automation ·
context persistence

## Initial AI Model

For the first prototype, use an existing readily-available model rather than
training a custom one. Plug in via the abstraction layer so the underlying model
can be swapped without redesigning the OS.

## Goal

The goal is not simply to build another operating system.

The goal is to explore what an operating system would look like if intelligence
were treated as a **native operating system capability** rather than an
application.

---

## Visual Identity

VOS wears a **Gotham** aesthetic, some years ahead and with the calm of macOS: black
glass, thin lines of light, the bat emblem in black metal within an instrument ring,
and motes of light that drift, and stream to the AI while it works. The frame holds one object. Earlier
cuts had a city skyline and a projector beam along the bottom; both competed
with the emblem and were cut.

Colour comes from **themes**, each one dark ramp and one accent. The one to begin
with is gunmetal and the yellow of the Bat-signal; the others are Detective, Batcave,
Joker, Red Hood, and Noir, which has no hue at all. The accent is a signal: it marks
what is on, what Enter means and what needs the user, and never fills a surface.
Contrast still does the work, so that everything can be read without the colour.
How light each part is, the same in every theme:

    VOID   #050505   fields, floating glass
    COAL   #0E0E0E   windows
    SLATE  #171717   title bars, cards
    IRON   #262626   buttons
    STEEL  #3A3A3A   selection
    FOG    #989898   secondary text
    ICE    #E0E0E0   primary text
    SIGNAL #FFFFFF   highlight, the light itself
    ACCENT           the theme's own colour

The emblem is traced from reference artwork rather than drawn by hand; see
`tools/gen_emblem.py`.

Type is Inter, and JetBrains Mono for whatever is exact: code, paths, the terminal.
Hierarchy comes from size and weight. Icons are thin lines of light;
nothing in the interface may look like a toy. Everything that moves does so at 60
frames a second. `docs/UI.md` has the numbers.

Canonical palette lives in `kernel/src/theme.rs`. Everything the user sees —
boot splash, shell, window manager — should read as the same system.

---

## Current Status

**Phase 1, step 0 complete:** bootable ISO (BIOS + UEFI) that boots a bare-metal
`no_std` Rust kernel and renders the animated Gotham boot splash directly to the
framebuffer. No AI, no scheduler, no filesystem yet — the splash holds and the
machine idles.
