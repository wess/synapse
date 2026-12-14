import { code, note } from "../markup";
import type { Page } from "../types";
import { releaseurl } from "../deploy";

export const install: Page = {
  path: "docs/install/index.html",
  title: "Install and connect",
  description: "Install Synapse on macOS or Windows, or build the Linux CLI, then connect your coding tools.",
  kind: "docs",
  toc: [
    { label: "Requirements", id: "requirements" },
    { label: "Linux setup", id: "linux" },
    { label: "macOS app", id: "app" },
    { label: "App updates", id: "updates" },
    { label: "Windows installer", id: "windows" },
    { label: "Install the CLI", id: "cli" },
    { label: "Shell integration", id: "shell" },
    { label: "Connect tools", id: "tools" },
    { label: "Devcontainers", id: "devcontainers" },
    { label: "Shared guidance", id: "guidance" },
    { label: "Manual connection", id: "manual" },
    { label: "Verify", id: "verify" },
  ],
  body: `
    <h2 id="requirements">Requirements</h2>
    <ul>
      <li>macOS desktop: Apple-silicon Mac running macOS 13 or later.</li>
      <li>Windows desktop: a Windows x64 machine with Direct3D 11.</li>
      <li>Linux CLI and MCP server: x86_64 or aarch64, any distribution. Release builds are static; building from source needs a current stable Rust toolchain and a C compiler/linker.</li>
      <li>At least one supported tool on <code>PATH</code>: Codex, Claude Code, pi, or Ainz.</li>
      <li>A writable <code>~/.local/bin</code>, or a custom path supplied through <code>SYNAPSE_BIN</code>.</li>
    </ul>

    <h2 id="linux">Install on Linux</h2>
    <p>Linux supports the CLI and MCP server through <code>synapsecore</code>. This build does not depend on the desktop UI. Each release includes static builds for x86_64 and aarch64 that run on Debian, Ubuntu, Alpine, and other distributions. The installer downloads the build for this machine, checks it against the release's published SHA-256, and installs it:</p>
    ${code("shell", `curl -fsSL https://raw.githubusercontent.com/wess/synapse/main/scripts/install.sh | sh
synapse connect
synapse status`)}
    <p>It installs to <code>/usr/local/bin</code> with root or passwordless <code>sudo</code>, and to <code>~/.local/bin</code> otherwise. <code>--version &lt;x.y.z&gt;</code> pins a release, and <code>--bin &lt;folder&gt;</code> chooses where the binary goes. To build from the <a href="https://github.com/wess/synapse">source repository</a> instead, run this from the repository root:</p>
    ${code("shell", `cargo build --release --locked --manifest-path crates/synapsecore/Cargo.toml
./crates/synapsecore/target/release/synapse-cli install
export PATH="$HOME/.local/bin:$PATH"
synapse connect
synapse status`)}
    <p>The install command copies the binary to <code>~/.local/bin/synapse</code>. Keep that directory on your shell's <code>PATH</code>. <code>synapse connect</code> connects tools installed on this machine; restart them to load the connection. Use <code>synapse status</code> for text status or <code>synapse mcp</code> to run the MCP server.</p>
    <p>On Linux, credentials use Synapse's encrypted vault. The Keychain backend is macOS-specific; the native desktop app ships for macOS and Windows. Continue with <a href="#verify">Verify the connection</a>; the app and app-based setup steps below apply to macOS.</p>

    <h2 id="app">Install the macOS app</h2>
    <ol>
      <li>Download <code>synapse.zip</code> from the <a href="${releaseurl}">latest release</a>.</li>
      <li>Extract the archive and move <strong>synapse.app</strong> into <strong>Applications</strong>. Do not install the CLI while the app is still inside Downloads or a mounted disk image.</li>
      <li>Open Synapse. The app is Developer ID signed and notarized by Apple, so it opens under default Gatekeeper settings with no security override.</li>
    </ol>
    ${note("Why move it first?", "The installed CLI is a small launcher that points into the signed application bundle. Moving the app later would leave that launcher pointing at the old location.")}

    <h2 id="updates">Keep the macOS app current</h2>
    <p>Synapse checks the latest GitHub release when it opens and hourly while it is running. Choose <strong>Synapse → Check for Updates…</strong> for an immediate check; the menu bar item offers the same action while the main window is hidden.</p>
    <p>An accepted update is downloaded, checked against its published SHA-256, verified as a signed Synapse bundle, and installed in place. If an open document has unsaved changes, Synapse leaves the new version ready for the next normal launch instead of forcing a restart or discarding work.</p>

    <h2 id="windows">Install on Windows</h2>
    <p>Download the <code>synapse.&lt;version&gt;.windows.x64.exe</code> installer from the <a href="${releaseurl}">latest release</a>. It installs the app and CLI for your user account. Open a new terminal after installation to use <code>synapse</code> by name. See the <a href="https://github.com/wess/synapse/blob/main/docs/windows.md">Windows guide</a> for build and verification steps.</p>

    <h2 id="cli">Install the CLI</h2>
    <p>Open <strong>Settings</strong> in Synapse and choose <strong>Install CLI</strong>, or run the application binary once from a terminal and use:</p>
    ${code("shell", `synapse install
synapse path
synapse version`)}
    <p>The default destination is <code>~/.local/bin/synapse</code>. If your shell cannot find it, add that folder to <code>PATH</code> and start a new shell.</p>
    ${code("shell", `export PATH="$HOME/.local/bin:$PATH"`)}
    <p>Synapse never overwrites an unrelated executable. A managed launcher has a sibling <code>.synapsereceipt</code> containing its digest so future installs can distinguish an update from a conflict.</p>

    <h2 id="shell">Enable shell integration</h2>
    <p>In <strong>Settings → Shell environments</strong>, choose <strong>Enable shell hook</strong>. Synapse detects your default zsh, bash, or fish shell, installs the CLI if needed, and adds one marked block to its startup file. Open a new terminal after the setting changes.</p>
    <table>
      <thead><tr><th>Shell</th><th>Managed startup file</th></tr></thead>
      <tbody>
        <tr><td>zsh</td><td><code>~/.zshrc</code></td></tr>
        <tr><td>bash on macOS</td><td><code>~/.bash_profile</code></td></tr>
        <tr><td>fish</td><td><code>~/.config/fish/config.fish</code></td></tr>
      </tbody>
    </table>
    <p>The app shows <strong>Needs repair</strong> if the managed block changes. Repair replaces only that block. Remove deletes only that block; already-running terminals retain the loaded hook until they close. Every changed existing startup file receives a <code>.synapsebackup</code> sibling and an atomic replacement.</p>

    <h2 id="tools">Connect tools</h2>
    <p>See <a href="../harnesses/">supported and custom harnesses</a> to add a connector with a TOML descriptor or contribute one through a PR.</p>
    <p>On the macOS Synapse dashboard, each detected tool shows its installation and connection state. Choose <strong>Connect</strong> for Codex, Claude Code, pi, or Ainz. Ainz's connector is reciprocal: the same action enables Ainz's native Synapse integration and shared memory, and <code>ainz synapse connect</code> performs the handshake from Ainz.</p>
    <p>Setup performs two changes as one rollback-protected operation:</p>
    <ol>
      <li>It registers the installed Synapse executable as a user-level MCP stdio server with the single argument <code>mcp</code>. For Ainz, its own reciprocal connection command also enables native shared memory and guidance. pi has no MCP client, so its step is <code>pi install npm:synapse-pi</code> instead: one package that starts the same server and offers the same tools.</li>
      <li>It creates <code>SOUL.md</code> when needed and appends or refreshes a small managed pointer in the tool’s global instruction file. Existing user content remains outside that block.</li>
    </ol>
    <p>The connected tool follows that pointer on launch, and the MCP server loads the same <code>SOUL.md</code> during initialization. The default guidance tells every connected tool to recall global plus current-project context, save confirmed reusable facts with project scope by default, use a Lean response first, and keep secrets out of memory.</p>
    <p>It also tells them to make the link visible: the first reply of a session opens with a single line such as <code>Synapse connected</code>, or <code>Synapse unavailable</code> with a short reason when a call fails. That line has no count: a focused recall is not a store census. A session hook may show an actual scoped count before the first reply, in which case the reply does not repeat the notice. The MCP server supplies the instruction itself, so guidance written before this behavior existed still produces the line without editing <code>SOUL.md</code>.</p>
    <table>
      <thead><tr><th>Tool</th><th>MCP store</th><th>Instruction file</th></tr></thead>
      <tbody>
        <tr><td>Codex</td><td><code>~/.codex/config.toml</code></td><td><code>~/.codex/AGENTS.md</code></td></tr>
        <tr><td>Claude Code</td><td><code>~/.claude.json</code></td><td><code>~/.claude/CLAUDE.md</code></td></tr>
        <tr><td>pi</td><td><code>~/.pi/agent/settings.json</code></td><td><code>~/.pi/agent/APPEND_SYSTEM.md</code></td></tr>
        <tr><td>Ainz</td><td><code>~/Library/Application Support/ainz/mcp.toml</code></td><td><code>~/Library/Application Support/ainz/AGENTS.md</code></td></tr>
      </tbody>
    </table>
    <p>Before changing a tool store or instruction file, Synapse creates a sibling <code>.synapsebackup</code>. If either half of setup fails, both files are restored.</p>

    <h2 id="devcontainers">Use Synapse with containers and devcontainers</h2>
    <p>There are two setups, and they differ in where the memory lives:</p>
    <ul>
      <li><strong>Host store over SSH.</strong> Install Synapse on the macOS or Linux host. From the host checkout, run <code>synapse devcontainer setup</code>, merge the generated settings, and rebuild. Inside the container, agents reach one approved project's memory over OpenSSH. Follow the <a href="../devcontainer/">devcontainer setup guide</a>.</li>
      <li><strong>Store on a Docker volume.</strong> Install nothing on the host. Each container installs Synapse and keeps the store on a named volume that every container mounting it shares. Run <code>synapse container setup</code> for the configuration, and read <a href="../containers/">Synapse in containers</a>.</li>
    </ul>
    <p>The <a href="../../tutorials/containers/">containers tutorial</a> walks through both.</p>

    <h2 id="guidance">Use one shared guidance file</h2>
    <p>Open <strong>Settings → Shared guidance</strong>. <strong>Open shared guidance</strong> edits the central <code>SOUL.md</code>. <strong>Sync pointers</strong> creates it if needed and refreshes every global pointer while preserving every line outside Synapse's managed blocks.</p>
    <p>If you want those global files to contain only those pointers, choose <strong>Consolidate guidance</strong> and confirm. Synapse moves their unmanaged content into <code>SOUL.md</code>, deduplicates simple shared rules, writes pointer-only global files, and keeps <code>.synapsebackup</code> siblings. This operation is never performed implicitly during connection setup.</p>
${code("shell", `synapse guidance show
synapse guidance sync
synapse guidance adopt --confirm`)}

    <h2 id="manual">Manual connection</h2>
    <p>The app is the recommended setup path because it detects stale executable paths and repairs them. If you need to register the server manually, use the installed CLI path:</p>
    ${code("shell", `codex mcp add synapse -- ~/.local/bin/synapse mcp
claude mcp add --scope user synapse -- ~/.local/bin/synapse mcp`)}
    <p>Then run <code>synapse guidance sync</code> so both global instruction files point to <code>SOUL.md</code>. Do not point an integration at a build artifact such as <code>target/debug/synapse</code>; cleaning the repository would break the connection.</p>

    <h2 id="verify">Verify the connection</h2>
    <ol>
      <li>Restart the connected tool so it reloads its MCP servers and instructions.</li>
      <li>Inspect its available tools. Synapse should expose <code>remember</code>, <code>recall</code>, <code>readmemory</code>, and <code>vaultstatus</code>.</li>
      <li>Ask it to remember one harmless confirmed convention, then recall it in a new session.</li>
      <li>Inspect the entry and its source in the macOS <strong>Memories</strong> screen, or use <code>synapse memory list</code> and <code>synapse memory show &lt;id&gt;</code> on Linux.</li>
    </ol>
    <p>If the dashboard shows a registered but disconnected state, the stored path is stale or its arguments differ from <code>["mcp"]</code>. Choose <strong>Repair</strong> in the app or remove and re-add the manual entry.</p>
  `,
};
