"""A backend that has much to send after an outage. Arguments: host, token, rounds, events in each."""
import json, logging, sys, time
from posthog import Posthog

host, token, rounds, size = sys.argv[1:]
logging.disable(logging.CRITICAL)
errors = []
client = Posthog(token, host=host, on_error=lambda error, batch: errors.append(len(batch)))
for number in range(int(rounds)):
    # Its queue has 10,000 places.
    for n in range(int(size)):
        client.capture("catch up python", distinct_id=f"user-{n % 500}", properties={"round": number, "n": n, "text": "x" * 500})
    # It returns early after two batches that failed, and the rest stays in the queue.
    end = time.monotonic() + 100
    while client.queue.unfinished_tasks and time.monotonic() < end:
        client.flush(None)
client.shutdown()
print(json.dumps({"errors": sum(errors)}))
