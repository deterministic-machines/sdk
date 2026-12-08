"""The same calls for asyncio. Needs dvm.run: DVM_API_KEY."""

import asyncio

from dvm import AsyncSandbox


# docs:start async
async def main() -> None:
    async with await AsyncSandbox.create("python:3.12") as sandbox:
        results = await asyncio.gather(
            sandbox.run(["python", "-c", "print(1)"]),
            sandbox.run(["python", "-c", "print(2)"]),
        )
        print([result.stdout for result in results])
        await sandbox.stop()
        point = await sandbox.seek()
        print(point.event)


asyncio.run(main())
# docs:end async
