import { code, note } from "../markup";
import type { Page } from "../types";
import { version } from "../deploy";

export const containerstutorial: Page = {
  path: "tutorials/containers/index.html",
  title: "Share memory between containers",
  description:
    "Install Synapse inside two containers, keep one store on a Docker volume they share, carry a decision from one to the other, and check that nothing lives where it could be lost.",
  kind: "tutorial",
  toc: [
    { label: "Outcome", id: "outcome" },
    { label: "Choose where memory lives", id: "choose" },
    { label: "Print the configuration", id: "configure" },
    { label: "Build the first container", id: "first" },
    { label: "Check the store", id: "check" },
    { label: "Store a decision", id: "store" },
    { label: "Recall it from a second container", id: "second" },
    { label: "See both on one mesh", id: "mesh" },
    { label: "What can go wrong", id: "wrong" },
    { label: "Clean up", id: "cleanup" },
  ],
  body: `
    <h2 id="outcome">Outcome and prerequisites</h2>
    <p>You will install Synapse in two containers and keep its store on a named Docker volume they share. Then you will store a decision in one container and recall it in the other. Nothing is installed on your host. By the end you will know which commands show whether the store is safe and where it lives, and how to remove it.</p>
    <ul>
      <li>Docker Desktop, OrbStack, Colima, or Docker Engine on Linux.</li>
      <li>VS Code with the Dev Containers extension, for the devcontainer path. Every step also has a plain <code>docker run</code> equivalent.</li>
      <li>An agent CLI to install in the container (Claude Code, Codex, or pi). It is optional until the step where you <a href="#store">store a decision</a>.</li>
      <li>About twenty minutes.</li>
    </ul>

    <ol class="steps">
      <li>
        <h3 id="choose">Choose where memory lives</h3>
        <p>Synapse works with containers in two ways:</p>
        <table>
          <thead><tr><th></th><th>Host store over SSH</th><th>Store on a Docker volume</th></tr></thead>
          <tbody>
            <tr><td>Installed on the host</td><td>Yes</td><td>No</td></tr>
            <tr><td>A container can reach</td><td>One project's <code>recall</code>, <code>readmemory</code>, and <code>remember</code></td><td>Everything, including the vault and the mesh</td></tr>
            <tr><td>Shared with</td><td>Host sessions and other granted containers</td><td>Every container mounting the volume</td></tr>
          </tbody>
        </table>
        <p>This tutorial covers the volume. If your host already runs Synapse and you want containers to see what host sessions know, follow the <a href="../../docs/devcontainer/">devcontainer SSH guide</a> instead. It takes one command on the host and a rebuild.</p>
      </li>

      <li>
        <h3 id="configure">Print the configuration</h3>
        <p>On any machine with Synapse, print the configuration:</p>
        ${code("shell", `synapse container setup`)}
        <p>If you don't have Synapse anywhere yet, copy the output from here. It is the same everywhere:</p>
        ${code("json", `{
  "mounts": ["source=synapse,target=/synapse,type=volume"],
  "containerEnv": { "SYNAPSE_DATA": "/synapse" },
  "postCreateCommand": {
    "synapse": "curl -fsSL https://raw.githubusercontent.com/wess/synapse/v${version}/scripts/install.sh | sh -s -- --version ${version} --data /synapse --connect"
  }
}`)}
        <p>The configuration does three things:</p>
        <ul>
          <li>The mount gives the container a named volume called <code>synapse</code>.</li>
          <li><code>SYNAPSE_DATA</code> tells every Synapse process in the container to keep its store there.</li>
          <li>The startup command installs the release, checks its SHA-256, takes ownership of the new volume (which starts out owned by root), and connects any agent CLI it finds.</li>
        </ul>
        <p>For Compose or <code>docker run</code>, use <code>--format compose</code> or <code>--format run</code>. The Compose version gives the volume a fixed <code>name:</code>. Without it, Compose prefixes the volume with the project name, and two projects end up with two separate stores.</p>
      </li>

      <li>
        <h3 id="first">Build the first container</h3>
        <p>Merge the snippet into <code>.devcontainer/devcontainer.json</code>. Append to any <code>mounts</code> you already have. If you already have a <code>postCreateCommand</code>, keep it under its own key in the object. The image needs <code>sh</code> and <code>curl</code> (or <code>wget</code>), which most devcontainer base images include. Then run <strong>Dev Containers: Rebuild Container</strong>.</p>
        <p>The creation log shows the installer:</p>
        ${code("text", `Downloading synapse-linux-x86_64.tar.gz ${version}
Installed synapse ${version} to /usr/local/bin/synapse
Store folder /synapse is ready`)}
        <p>Without VS Code, this does the same thing:</p>
        ${code("shell", `docker run -it --name first -v synapse:/synapse -e SYNAPSE_DATA=/synapse debian:bookworm-slim bash
apt-get update && apt-get install -y curl
curl -fsSL https://raw.githubusercontent.com/wess/synapse/main/scripts/install.sh | sh -s -- --data /synapse`)}
      </li>

      <li>
        <h3 id="check">Check the store before trusting it</h3>
        <p>In a container terminal, run:</p>
        ${code("shell", `synapse container status`)}
        ${code("text", `Storage
  Folder       /synapse
  Filesystem   ext4 (local disk)
  Container    yes
  This host    linux:07dd1f40-…:4026532485:61093
  Elsewhere    0 open sessions, 0 workers from other containers or machines`)}
        <p>Check two lines:</p>
        <ul>
          <li><code>Folder</code> should be the volume. If it shows a path under your home directory, <code>SYNAPSE_DATA</code> isn't set and the store is in the container's own layer, which the next rebuild deletes. Status warns about that.</li>
          <li><code>Filesystem</code> should say <code>local disk</code>. A named volume is on the Docker engine's own disk. A folder bind-mounted from your Mac shows up as <code>virtiofs</code> or <code>fakeowner</code>, and status warns that SQLite locks aren't reliable there.</li>
        </ul>
        ${note("Why not mount a folder from the Mac?", "Two processes writing one SQLite file have to see each other's locks. Processes inside the Docker VM see each other's locks. A process on macOS and one in the VM, reaching the same file through a file share, may not. A named volume never crosses that boundary.")}
      </li>

      <li>
        <h3 id="store">Store a decision</h3>
        <p>If you installed an agent CLI, start a session and tell it a project decision. For example: "We pin Postgres to 16 in every compose file. Remember that." Without an agent, use the CLI:</p>
        ${code("shell", `echo "Pin Postgres to 16 in every compose file." | synapse memory add --global`)}
        ${code("text", `Stored memory #1`)}
      </li>

      <li>
        <h3 id="second">Recall it from a second container</h3>
        <p>Open a second devcontainer, for example a different repository, with the same snippet, or start one by hand:</p>
        ${code("shell", `docker run -it --rm -v synapse:/synapse -e SYNAPSE_DATA=/synapse alpine:3.20 sh
apk add curl
curl -fsSL https://raw.githubusercontent.com/wess/synapse/main/scripts/install.sh | sh -s -- --data /synapse
synapse memory list postgres`)}
        ${code("text", `1	global	-	Pin Postgres to 16 in every compose file.`)}
        <p>An agent in this container gets the same memory from <code>recall</code>. Both containers write to the same SQLite file on the volume, using the same locks two terminals on one machine would.</p>
        ${note("Same user, same version", "The store is owner-only. Run every container as the same user ID, usually 1000 in devcontainer images. Keep every container on the same Synapse version: a newer version upgrades the store, and an older one then refuses to open it until it is upgraded too.")}
      </li>

      <li>
        <h3 id="mesh">See both containers on one mesh</h3>
        <p>The agent mesh is stored in the same database, so these containers already share one. Turn it on once from either container:</p>
        ${code("shell", `synapse settings mesh on`)}
        <p>Start an agent session in each container. Agents in one container can now message agents in the other, and hand them work. From either container, <code>synapse container status</code> counts the other container's sessions under <code>Elsewhere</code>.</p>
        <p>Each container has its own process table, so Synapse never checks liveness of, or signals, a process from another container. A worker started in the first container can only be stopped from there. Stopping it from the second container says so instead of killing the process that happens to have the same ID locally.</p>
      </li>

      <li>
        <h3 id="wrong">What can go wrong</h3>
        <table>
          <thead><tr><th>You see</th><th>It means</th><th>Do this</th></tr></thead>
          <tbody>
            <tr><td><code>… is not yours and there is no sudo to change that</code></td><td>The new volume is owned by root and the container user can't take it.</td><td>Run once as root: <code>docker run --rm -v synapse:/synapse alpine chown 1000:1000 /synapse</code>.</td></tr>
            <tr><td><code>this store is at schema N and Synapse X only understands M</code></td><td>Another container on the volume runs a newer Synapse.</td><td>Install the same version in this container. Your memory is intact.</td></tr>
            <tr><td><code>Filesystem   virtiofs (shared with another machine)</code></td><td>The store is in a folder shared from your host.</td><td>Mount a named volume at <code>SYNAPSE_DATA</code> instead.</td></tr>
            <tr><td>Memory from one container is missing in another</td><td>They mount different volumes. Compose may have prefixed the name.</td><td>Compare <code>docker volume ls</code>. Give the volume a fixed <code>name:</code>.</td></tr>
          </tbody>
        </table>
      </li>

      <li>
        <h3 id="cleanup">Clean up</h3>
        <p>The store is the volume, so removing the volume removes every memory and vault value in it. Export a copy first if you want one:</p>
        ${code("shell", `synapse data export /tmp/synapse-backup.db   # inside a container
docker volume rm synapse                       # on the host, once no container uses it`)}
        <p>Remove the mount, <code>containerEnv</code>, and <code>postCreateCommand</code> entries from <code>devcontainer.json</code> before rebuilding. Next, read <a href="../continuity/">Carry one decision between tools</a> to see how one memory works across Claude Code, Codex, and pi.</p>
      </li>
    </ol>
  `,
};
