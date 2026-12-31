"""Interactive sandbox, replay, account and billing operations."""

from dvm.connection import call as _call, connect
from dvm.errors import ApiError, NetworkError
from dvm.point import Output


class AsyncClient:
    def __init__(self, *, api_key: str | None = None, api_url: str | None = None):
        self._client = connect(api_key, api_url)

    async def events(self, output: int | None = None, *, ci: bool = False):
        """A fresh ready event and snapshot follow each reconnection."""
        stream = await _call(self._client.events, {"output": output, "ci": ci})
        yield await _call(stream.next)
        while True:
            try:
                event = await _call(stream.next)
            except NetworkError:
                continue
            except ApiError as refusal:
                if refusal.status not in (502, 503, 504):
                    raise
                continue
            yield event

    async def command_input(self, sandbox: int):
        return CommandInput(await _call(self._client.command_input, sandbox))

    async def me(self):
        return await _call(self._client.me)

    async def sign_out(self):
        return await _call(self._client.sign_out)

    async def billing(self):
        return await _call(self._client.billing)

    async def checkout(self):
        return await _call(self._client.checkout)

    async def billing_portal(self):
        return await _call(self._client.billing_portal)

    async def leave_waitlist_details(self, details: dict):
        return await _call(self._client.leave_waitlist_details, details)

    async def api_keys(self):
        return await _call(self._client.api_keys)

    async def create_api_key(self, name: str):
        return await _call(self._client.create_api_key, name)

    async def revoke_api_key(self, id: int):
        return await _call(self._client.revoke_api_key, id)

    async def ssh_access(self):
        return await _call(self._client.ssh_access)

    async def github_ssh_keys(self):
        return await _call(self._client.github_ssh_keys)

    async def import_github_ssh_keys(self, fingerprints: list[str]):
        return await _call(self._client.import_github_ssh_keys, fingerprints)

    async def add_ssh_key(self, label: str, public_key: str):
        return await _call(self._client.add_ssh_key, label, public_key)

    async def remove_ssh_key(self, id: int):
        return await _call(self._client.remove_ssh_key, id)

    async def cli_login(self, token: str):
        return await _call(self._client.cli_login, token)

    async def approve_cli_login(self, token: str):
        return await _call(self._client.approve_cli_login, token)

    async def start_login(self, machine: str):
        return await _call(self._client.start_login, machine)

    async def collect_login(self, token: str):
        return await _call(self._client.collect_login, token)

    async def sandboxes(self, before: int | None = None, product: str | None = None):
        return await _call(self._client.sandboxes, before, product)

    async def sandbox(self, sandbox: int):
        return await _call(self._client.sandbox, sandbox)

    async def check_form(self, form: dict):
        return await _call(self._client.check_form, form)

    async def enqueue(self, draft: dict):
        return await _call(self._client.enqueue, draft)

    async def branch_sandbox(self, sandbox: int, at: dict):
        return await _call(self._client.branch_sandbox, sandbox, at)

    async def branch_many(self, sandbox: int, request: dict):
        """Not retried once it may have reached dvm.run: a lost answer can
        hide a batch it made."""
        return await _call(self._client.branch_many, sandbox, request)

    async def sandbox_history(self, sandbox: int):
        return await _call(self._client.sandbox_history, sandbox)

    async def sandbox_boots(self, sandbox: int):
        """The boots of the machine the recording ``sandbox`` belongs to,
        and ``upgrade_to``, the newer release it can upgrade to, when one is
        offered."""
        return await _call(self._client.sandbox_boots, sandbox)

    async def reboot_sandbox(self, sandbox: int):
        """Reboots the running session ``sandbox``: the machine's next boot,
        from the files it saved, on the same release; it may still be
        queued. dvm.run
        takes one reboot of a recording at most, so a retry answers with
        that boot or a conflict, never a second one."""
        return await _call(self._client.reboot_sandbox, sandbox)

    async def upgrade_sandbox(self, sandbox: int, release: str):
        """Reboots the running session ``sandbox`` onto ``release``, the
        newer release its boots offer as ``upgrade_to``. Answers once dvm.run
        accepts, which can take a while as the runner fetches the release.
        The same request again answers with the same boot. Another release,
        or a reboot, is a conflict."""
        return await _call(self._client.upgrade_sandbox, sandbox, release)

    async def delete_sandbox(self, sandbox: int):
        return await _call(self._client.delete_sandbox, sandbox)

    async def set_network(self, sandbox: int, network: dict):
        return await _call(self._client.set_network, sandbox, network)

    async def set_keep_running(self, sandbox: int, keep_running: bool):
        """Whether the session ``sandbox`` keeps running while none of its
        commands does."""
        return await _call(self._client.set_keep_running, sandbox, keep_running)

    async def set_evaluation(self, sandbox: int, evaluation: dict):
        """Replaces its owner's evaluation of the ended ``sandbox``: a
        ``label``, whether it ``passed``, and an optional ``detail``."""
        return await _call(self._client.set_evaluation, sandbox, evaluation)

    async def act(self, sandbox: int, action: str):
        return await _call(self._client.act, sandbox, action)

    async def create_build(self, build: dict, source: bytes | None = None):
        """Queues a build. ``source`` is the gzipped tar a local installable
        is of. Not retried once it may have reached dvm.run: a lost answer
        can hide a build it made."""
        return await _call(self._client.create_build, build, data=source)

    async def builds(self, before: int | None = None):
        return await _call(self._client.builds, before)

    async def build(self, build: int, newer_than: int | None = None):
        """The build at once, or once it is newer than the version last
        seen."""
        return await _call(self._client.build, build, newer_than)

    async def build_log(self, build: int, offset: int):
        """Read from ``offset``, waiting for new log bytes while the build runs."""
        return await _call(self._client.build_log, build, offset)

    async def stop_build(self, build: int):
        return await _call(self._client.stop_build, build)

    async def delete_build(self, build: int):
        """Deletes the build, its artifact and its recordings."""
        return await _call(self._client.delete_build, build)

    async def stats(self, sandbox: int):
        return await _call(self._client.stats, sandbox)

    async def timeline(self, sandbox: int):
        return await _call(self._client.timeline, sandbox)

    async def sandbox_output_after(self, sandbox: int, offset: int, stderr_offset: int) -> Output:
        """One page of raw output. Command sessions frame all replies on stdout."""
        _, stdout, stderr = await _call(self._client.sandbox_output_after, sandbox, offset, stderr_offset)
        return Output(stdout, stderr)

    async def call_output(self, sandbox: int, call: int):
        return await _call(self._client.call_output, sandbox, call)

    async def seek(self, sandbox: int, seek: dict, after: int | None = None):
        return await _call(self._client.seek, sandbox, seek, after)

    async def inspection(self, sandbox: int):
        return await _call(self._client.inspection, sandbox)

    async def prepare_inspection(self, sandbox: int):
        return await _call(self._client.prepare_inspection, sandbox)

    async def inspection_stops(self, sandbox: int):
        return await _call(self._client.inspection_stops, sandbox)

    async def inspection_stats(self, sandbox: int):
        return await _call(self._client.inspection_stats, sandbox)

    async def inspection_events(self, sandbox: int):
        return await _call(self._client.inspection_events, sandbox)

    async def step_inspection(self, sandbox: int, step: dict):
        return await _call(self._client.step_inspection, sandbox, step)

    async def continue_inspection(self, sandbox: int, resume: dict):
        return await _call(self._client.continue_inspection, sandbox, resume)

    async def pause_inspection(self, sandbox: int):
        return await _call(self._client.pause_inspection, sandbox)

    async def stop_stack(self, sandbox: int, stop: int):
        return await _call(self._client.stop_stack, sandbox, stop)

    async def file_status(self, sandbox: int, stop: int | None, file: int):
        return await _call(self._client.file_status, sandbox, stop, file)

    async def file_entries(self, sandbox: int, stop: int | None, file: int, start: int):
        return await _call(self._client.file_entries, sandbox, stop, file, start)

    async def file_bytes(
        self, sandbox: int, stop: int | None, file: int, offset: int, length: int
    ):
        return await _call(self._client.file_bytes, sandbox, stop, file, offset, length)

    async def file_contents(self, sandbox: int, stop: int | None, file: int):
        return await _call(self._client.file_contents, sandbox, stop, file)

    async def ask_file_changes(self, sandbox: int, request: dict):
        return await _call(self._client.ask_file_changes, sandbox, request)

    async def file_changes_after(self, sandbox: int, export: int, length: int):
        return await _call(self._client.file_changes_after, sandbox, export, length)

    async def download_changes(self, sandbox: int, export: int):
        return await _call(self._client.download_changes, sandbox, export)

    async def make_film(self, sandbox: int):
        return await _call(self._client.make_film, sandbox)

    async def film(self, sandbox: int, offset: int | None = None):
        return await _call(self._client.film, sandbox, offset)

    async def film_header(self, sandbox: int):
        """What `film(sandbox)` says of the film, without its bytes: a
        controller that predates the ask answers as `film(sandbox)` does."""
        return await _call(self._client.film_header, sandbox)

    async def stop_screen(self, sandbox: int, stop: int):
        return await _call(self._client.stop_screen, sandbox, stop)

    async def live_screen(self, sandbox: int, after: int | None = None):
        return await _call(self._client.live_screen, sandbox, after)


class CommandInput:
    def __init__(self, handle):
        self._handle = handle

    async def run(self, run: dict, newest: int | None = None) -> int:
        return await _call(self._handle.run, run, newest)

    async def run_first(self, run: dict) -> int | None:
        return await _call(self._handle.run_first, run)

    async def stdin(self, command: int, data: bytes) -> None:
        await _call(self._handle.stdin, command, data=data)

    async def close_stdin(self, command: int) -> None:
        await _call(self._handle.close_stdin, command)

    async def flush(self) -> None:
        await _call(self._handle.flush)
