# Synapse in containers

Synapse runs inside Docker containers, VS Code devcontainers, and Compose
services. There are two ways to set it up, and they differ in where the memory
lives.

| | Host store over SSH | Store on a Docker volume |
|---|---|---|
| Where Synapse is installed | On the host only | In each container |
| Where memory lives | The host's store | A named Docker volume |
| What a container can do | `recall`, `readmemory`, and `remember` for one project | Everything Synapse does, including the vault and the agent mesh |
| Shared with | Host sessions, and every container granted that project | Every container that mounts the volume |
| Setup | `synapse devcontainer setup` on the host | `synapse container setup`, then install in the image |
| Guide | [Devcontainer over SSH](devcontainer.md) | This page |

Use the host store if you already run Synapse on your Mac or Linux machine and
want containers to share what your host sessions know. Use a volume if you would
rather install nothing outside your containers, or the containers run on a
machine you don't otherwise use.

You can combine them. A volume store and a host store are separate stores. To
carry memory between them, use [encrypted sync](sync.md).

## Set up a volume store

1. Print the configuration:

   ```sh
   synapse container setup                    # devcontainer.json
   synapse container setup --format compose   # a compose service
   synapse container setup --format run       # docker run flags
   ```

   It prints the same thing on any machine. You can also copy it from here:

   ```json
   {
     "mounts": ["source=synapse,target=/synapse,type=volume"],
     "containerEnv": { "SYNAPSE_DATA": "/synapse" },
     "postCreateCommand": {
       "synapse": "curl -fsSL https://raw.githubusercontent.com/wess/synapse/vX.Y.Z/scripts/install.sh | sh -s -- --version X.Y.Z --data /synapse --connect"
     }
   }
   ```

   `--volume <name>` picks a different volume, which is a separate store.
   `--path <dir>` mounts it somewhere other than `/synapse`.

2. Merge the configuration into `.devcontainer/devcontainer.json` and rebuild the
   container. The installer:
   - downloads the static Linux build and checks it against the release's
     SHA-256;
   - takes ownership of the volume if it is still owned by root, as a new volume
     is;
   - runs `synapse connect` for the agent CLIs it finds.

   The image needs `sh` and either `curl` or `wget`.

3. Check the store from a container terminal:

   ```sh
   synapse container status
   ```

   ```text
   Storage
     Folder       /synapse
     Filesystem   ext4 (local disk)
     Container    yes
     This host    linux:07dd1f40-…:4026532485:61093
     Elsewhere    1 open sessions, 0 workers from other containers or machines
   ```

   `Filesystem` should say `local disk`. `Elsewhere` counts sessions and
   workers that other containers have open on the same volume.

To install Synapse when the image is built rather than when the container
starts, add this to the Dockerfile:

```dockerfile
RUN curl -fsSL https://raw.githubusercontent.com/wess/synapse/main/scripts/install.sh | sh
```

Then set `SYNAPSE_DATA`, mount the volume, and run `synapse connect` once your
agent CLI is installed.

## Rules for sharing a volume

- **Use a named volume, not a folder from your Mac.** SQLite needs file locks
  that every process sees. A named volume lives on the Docker engine's own Linux
  disk, so it qualifies. A bind mount from macOS or Windows goes through a file
  share into the engine's VM (`virtiofs`, `fakeowner`, `grpcfuse`), and a lock
  taken on one side can be missed on the other. The same goes for NFS and SMB.
  `synapse container status` and `synapse doctor` both warn when the store is on
  one of these.
- **Keep `SYNAPSE_DATA` on the volume.** Without it, the store lives in the
  container's own layer and is deleted with the container. `container status`
  says so.
- **Run every container as the same user ID.** The store is owner-only (`0700`),
  so a container running as a different UID can't open it. Devcontainer images
  usually use UID 1000.
- **Run every container on the same Synapse version.** A newer version upgrades
  the store when it opens it. An older version then refuses the store and names
  both schemas; it does not risk damaging it. Pin `--version` in the installer,
  which `container setup` does for you.
- **Use one volume per trust boundary.** Every container that mounts the volume
  can read all of its memory and vault. Use `--volume` to give unrelated work its
  own store.

## The agent mesh across containers

The mesh is a set of tables in the store, so containers that share a volume also
share a mesh. An agent in one container can message, wait on, and hand work to
an agent in another. Turn it on once from any container with
`synapse settings mesh on`.

Each container has its own process table: process 42 in one container is a
different process from process 42 in another, or doesn't exist at all. Synapse
records which process table every session and worker belongs to, and only
checks liveness or signals processes in its own:

- A container never stops, reaps, or reports as gone a worker started in
  another container. `stopworker` on such a worker says where to stop it.
- A session from another container is closed when that container's session
  leaves. If the container was removed without closing it, the session is
  closed once it has been silent for a day.

Before 1.22.0, a container could mark another container's session as ended.
When cleaning up orphaned workers, it could also send a stop signal to whatever
process in its own container happened to have the other container's process ID.
Upgrade every container that shares a volume.

## Security

- The memory store is SQLite protected by file permissions, and is not
  encrypted. Vault values are encrypted (XChaCha20-Poly1305) under a key kept in
  the same folder. Anyone who can mount the volume as its owner can read both.
  Treat the volume the way you would treat a home directory.
- `synapse container setup` prints configuration and does nothing else. It never
  calls Docker and writes no files.
- The installer refuses a download whose SHA-256 does not match the release's
  published checksum. It changes nothing outside its install folder and the
  `--data` folder.
- The host-store mode keeps the narrower boundary: a container gets one
  project's memory and nothing else. If that is the boundary you want, use the
  [devcontainer guide](devcontainer.md).

## Release builds

Each release includes `synapse-linux-x86_64.tar.gz` and
`synapse-linux-aarch64.tar.gz`, each with a `.sha256` file. They are static musl
builds of `crates/synapsecore`, without the desktop app, so one binary runs on
Debian, Ubuntu, Alpine, and any other image with a Linux kernel and a shell.
`scripts/linux` builds them and tests them in Alpine and Debian, including two
containers sharing one volume. CI and the Release workflow both run it.
