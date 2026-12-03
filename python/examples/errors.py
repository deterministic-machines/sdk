"""What a refusal is, as the SDK raises it. Needs dvm.run: DVM_API_KEY."""

from dvm import ApiError, InvalidRequestError, Sandbox, SandboxFailedError

# docs:start errors
try:
    with Sandbox.create("alpine:3.20", command=["true"], cpus=64) as sandbox:
        sandbox.wait()
except InvalidRequestError as refused:
    print(refused.status, refused.message)
except SandboxFailedError as failed:
    print("dvm ended it:", failed.reason)
except ApiError as refused:
    if refused.status == 402:
        print("out of credit:", refused.message)
    elif refused.status == 403:
        print("not let in yet:", refused.message)
    else:
        raise
# docs:end errors
