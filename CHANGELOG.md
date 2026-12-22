# Changelog

## Unreleased

- `env set` refuses a key the node's start refuses or skips (a dotted key, or one with a part named `__proto__`, `prototype` or `constructor`), and a `.env` that already holds a dotted key or a name of the earlier node; the message names the key. Before, it wrote them and `env get` showed them.
- `HEARTWOOD_PATH_*`, `HEARTWOOD_TOKEN`, `HEARTWOOD_NETWORK_NAME` and `HEARTWOOD_ENV` are never read from `.env` (the node sets them before it reads the file). `env set` now refuses them and says where to set each, a start whose `.env` holds one warns that the line is not read, and the message for `CORE_PATH_*` says to set `HEARTWOOD_PATH_*` in the process's environment or the unit.
- A plain `heartwood update` on a channel whose newest release is older than the installed one installs nothing, says `the channel is behind this binary: ...` as `--check` does, and exits with 0. Before, it stopped with the downgrade refusal (exit 1). A downgrade still needs `--to TAG --yes`.
- Without `--network`, `relay run`, `forger run` and `forger confirm-record` refuse a broken `config.json` with its path and reason, and a missing network names the file read. `log --follow` shows the last lines written before a rotation. `config forger` refuses `--force` beside a pending-key flag. A passphrase file above 64 KiB is named as such. Two start errors (the finality anchor's block, the release checkpoint) say the way out.
- `snapshot rollback` now honours `databaseRollback.maxBlockRewind` of the relay's `heartwood-blockchain` entry in `app.json` (10,000 blocks by default): a rollback that removes more blocks is refused before anything is deleted and names the bound. Before, the option was checked at the start and never read. To roll back further, raise the bound.
- **The indexer must be rebuilt from genesis.** Its index schema goes from version 6 to version 8 (version 7 marks a version-6 index with sealed history, so a plain index skips it). The new indexer refuses an index of an earlier version and says how to rebuild it: stop the indexer, delete `<data>/indexer` and `<data>/database` and nothing else in the data directory, and start it again to index the chain from its relay.
- The indexer's `/account/balance` nonce now counts a swap that executes an account's offer (the maker) and a name claim that takes its name (the holder), as the relay does. Before, the indexer kept the nonce of the account's last own transaction, so a client reading it built a transaction with a used nonce.
- The indexer's `/account/balance` and `/account/all-balances` read an account's other assets by asset and no longer walk its whole balance history, so an account with a long history is as fast as a new one.
- The indexer counts a refused request to `/asset/transactions`, `/asset/holders`, `/lock/list` or `/swap/list` toward the client's three requests at once when the refusal has to read the index. Before, one client could take all 32 work places with such requests while the index was busy.
- `/search/blocks`, `/search/missed-slots` and `/search/votes` of the indexer answer `validator_not_found` for a validator that was registered only after `max_block`. Before, they answered with an empty page.
- The indexer's `/account/keys` now shows the key a swap offer carried for a maker that had none, as `account_key_carried` at the swap. Before, such an account showed `none` and no events.
- `genesis team-lock draft` verifies a schedule and writes one unsigned ROOT transfer with 16 escrow IDs for offline comparison. Distribution rehearsals combine credits across pools and show each source amount.
- The forger, `forger confirm-record` and `doctor` explain when to use `--never-signed ADDRESS` for a first block. A missing record still stops signing by default.
- The indexer lists registered names at `/name/list`. Filter by prefix and page through holders, original registration heights and validator status at one block.
- The indexer refreshes its configured relay on each peer check so a synced index at the tip stays in `following` between replies.
- `config publish` gives the indexer's P2P listener a port of its own: the `indexer` profile of `app.json` sets `server.port` of its `heartwood-p2p` entry to the number after the indexer's port (7671, 17671 on the testnet, 27671 on a development network). Before, the indexer took the relay's `HEARTWOOD_P2P_PORT` from its `.env` and could not start beside its relay ("address already in use"). Nothing changes in an existing configuration: an `app.json` written before keeps working as it is, and an indexer whose `.env` sets its own `HEARTWOOD_P2P_PORT` keeps that port. To start an indexer beside its relay, add `"port": 17671` (your network's number) next to `"hostname": "127.0.0.1"` in that entry. A `config publish --force` writes the new `app.json`, whose port then wins over `HEARTWOOD_P2P_PORT` in the `.env`.
- Relay `/asset/list` accepts `holder` for current asset authorities and `pending` for proposals. An account can find both even with a zero balance.
- A relay's `/network/status` reports `synced: true` only while its own tip is current. A relay left level with peers that are as stuck as it is now reports `synced: false`.
- A relay counts the seated validators that announce an activation its software does not know. The peer warning, `metadata.unknown_activation` in `/network/status` and the doctor's `sync.state` name the activation and its count of seats.
- When 36 of 53 seats (the finality supermajority) announce an activation a relay's software does not know, the relay stops below its height, refuses its forgers the rounds there and reports stage `upgrade_required`. Fewer seats change nothing. The relay keeps the announcements across restarts, takes no block back, and follows on once it runs the release that schedules the activation.
- A seat now also counts toward an announced activation through its own online attestation. A forger whose milestones schedule an activation names it in the version text its consensus key signs (`+at.H.v`, with the release in compact form when it fits), and a relay counts each seated validator whose newest verified attestation names it, whichever peer carried it. The hello count stays as a second source, each seat counts once, and the hold still needs 36 of 53 seats. Older relays forward the text unchanged. The relay keeps these counts across restarts.
- A forger now takes the next of its `relays` that is ready when its relay does not allow forging (the relay is not synced, or counts fewer than 27 of the 53 seated validators online) in two attempts in a row, as it already did for a relay out of sync. It warns once for each run of such attempts. A slot still gets at most one block. Before, it stayed with that relay and only a debug line said so. With more than one relay it also reads the relay's network state outside its own slots, once a round, so that a relay that was cut off from the network for long no longer names those slots by its own old order.
- The forger names the reason when a relay refuses the link of a validator (such as `validator_key_mismatch`), at most once in five minutes for each relay and key. It writes the same attestation failure at most once a minute instead of at every retry.
- `/finality/proof` no longer gives a proof that its verifier refuses, or names a finalizing height the verifier does not get, after a validator entered the seated set twice since the trusted block, or after an election that took effect before the verifier held its block final. For a target between such an election and its effect it answers `successor: false`. The verifier and the proof format are unchanged.
- `start all --forger`, `restart all` and `heartwood update` restart a halted network. Their sync wait also ends when the relay has stood level with its peers at one height for a minute, unsynced only because its tip is old, and says `halted network:`. The relay's own status still reports `synced: false` until a new block arrives.
- The doctor reads the status a relay writes while it holds below an activation its software does not know (`stage: upgrade_required`). `sync.state` now fails with `upgrade-required` (exit code 2) instead of the relay reading as unknown (exit code 0).
- A branch switch no longer drops a sender's queued transactions when the new branch already used the nonce of a re-added one.
- `restart all` and `start all --forger` refuse, before stopping or starting any role, when a relay that serves no API cannot be waited for. Before, the forger was left stopped.
- `restart all`, `start all --forger` and `heartwood update --restart` also refuse before stopping any role when the relay's API is bound to an address that is not loopback, whose sync they cannot read. Before, they stopped the forger, waited the whole `--sync-timeout` and left it stopped.
- `heartwood update --rollback` reads the relay's tip from its store when its API gives none. With no tip at all, a version floor that is only scheduled no longer refuses the rollback as if it were in force: it needs `--yes`. A floor in force from the first height still refuses.
- `heartwood update --rollback` refuses when the binary in place is not the one `installed.json` records (one installed by hand after the update). Before, it replaced that binary, deleted it after the restart and named the recorded release instead.
- `start` through a unit, `restart all`, `start all` and `heartwood update` read a unit's `Wants=` with its drop-ins too, so a forger's unit that wants its relay only from a drop-in is named and its stopped relay counted.
- `heartwood update` reads a unit's `ExecStart` with its drop-ins, as systemd runs it, for the checks before and after a restart and for the new binary's check of the command line. Before, a drop-in that ran another file left the role on the old binary while the update reported success.
- `heartwood update --restart` starts compatible stopped roles, forgers included, as `start all --forger` does. The guide's forger rule and the code's notes now say so; `start all` without `--forger` and `restart all` still start no stopped forger.
- `forger start` and `core start` open the forger's signing record before they start anything, and refuse when it does not read. Before, the supervisor started such a forger again and again. `core run --never-signed` refuses an address the key file does not hold before its relay starts, and `config forger` without `--force` also names the active key it would replace.
- The supervisor reads the version of the program at each start of the node, so `status` shows the new version once a role was started again after an update. A restart that fails because the program is missing for a moment is tried again after a pause. A state file that a power cut left empty counts as none.
- While a large store is checked and read back at the start, the log names the step every 30 seconds, and it says when the node reads the same store a second time.
- The doctor shows why a role that keeps restarting does not start (`relay.start-errors`, `forger.start-errors`). `quorum.attestation` no longer warns about a relay on another machine, whose link is authenticated, and reads the logs when the system hides the sockets of a node that holds keys. The doctor reads the rotated log that was written last, and `version.installed` says that a `chmod`, a `chown` or a new hard link of the binary can cause its warning.
- Like `start`, `restart <role>` now checks that the systemd unit stays active for about a second. If the node exits at startup, the command reports the unit's state and shows how to read its journal.
- **A milestones file by height that sets a different `activeValidators` in a later entry is now refused at load** (`active_validators_changed`), as a file by slot already was. An operator with such a file sets the first entry's value in every entry that names the key, or removes the key from the later entries, before starting the new release. The published testnet file sets the key once and is not affected.
- On a chain counted by slot, a relay now counts the attestation of the previous round from a validator that waited for a seat in that round, as it already did for a seated one. Before, a newly seated validator was missing from the forging gate of other relays until its attestation of the new round arrived.

- `start all --forger` and `heartwood update --restart` no longer start a forger whose token's relay stays stopped because an indexer runs, or ran last and is started in its place: the forger is left with `not started: <forger>: its relay <relay> stays stopped beside <indexer>`, as beside a core. A token with no relay keeps its forger. No plan waits for an indexer's sync any more, and `update --restart` now prints the notes of its plan.

- `heartwood update` reads a unit's lines as systemd does: space around the `=` (`ExecStart = ...`) is dropped, a line that ends in `\` is joined to the next, and a comment line is skipped, inside a folded line too. Before, a drop-in that wrote `ExecStart = ` with spaces was not seen, so the update could accept a unit that went on running the old binary, and a folded command was cut at the fold and a good unit refused.

- `heartwood update --restart-relay` (and the other role flags) on a release that is already installed restarts the running role it names, and says so, as on an install. Before, it printed `up to date`, exited 0 and restarted nothing, so the relay went on with the old binary. `--restart` on the current release still starts only stopped roles.

- An update whose restart fails after the binary was replaced, and that puts the earlier binary back, now also puts back the earlier `heartwood.prev` and `installed.json`. Before, it had already deleted them, so a later `heartwood update --rollback` refused.

## v0.2.0-testnet.1

- Upgrade all testnet nodes before height 36,000. Protocol 3 and a minimum peer version of 0.2.0 take effect at that height.
- From the first produced round opener at or above 36,000, election checks run every three rounds. New jail terms last 68 checks. A validator that misses every assignment for 24 complete rounds is temporarily resigned once the covering block is final.
- Network status and signed validator attestations include the full release label when available.
- A syncing node no longer disconnects a matching peer while its own finality advances during the check.
- Relay pools count blocks produced in the last three rounds as online evidence for votes. The validator list and detail routes report the relay's `vote_offline` check.

## v0.1.0-testnet.7

- The updater reports stopped forgers and gives the command to start an affected forger once its relay is synced.
- An update that needs to wait for a relay with no API refuses before stopping any role and points to `--no-restart`.
- `service install --dry-run` prints the unit. Forger signing-record warnings appear before installation writes the unit.
- `doctor` checks per-validator signing records on chains that use them.

## v0.1.0-testnet.5

- Forger units accept `--never-signed ADDRESS` for validators signing for the first time.
- The first signature waits for a synced relay and writes the validator's signing record.
- Service installation warns when a configured validator has no signing record.

## v0.1.0-testnet.4

- Relays without a hosted validator list admit forgers for registered validators waiting for a seat.
- Relay pools accept votes for waiting validators without requiring an attestation.
- Relay status replies carry up to 16 waiting validators’ attestations.
