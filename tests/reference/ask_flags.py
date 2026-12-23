"""What a running PostHog answers for the flags of every person, with the reasons:
    python3 -I tests/reference/ask_flags.py OUTPUT.json
Fails if the flag on a cohort does not say what the properties of a person say. So it is
known which side is right when a moved instance answers something else.
"""
import collections
import concurrent.futures
import json
import os
import pathlib
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1] / "differential"))

from collect import Side

NS = "u~"


def wanted(properties):
    """The cohort `payers` in definitions.py."""
    return properties.get("run") == NS and properties.get("plan") in ("pro", "enterprise")


def judge(persons, answers, key="u_cohort"):
    """Persons for whom the flag does not say what it should, and those with errors."""
    wrong, failed = [], []
    for uuid, properties in persons.items():
        answer = answers[uuid]
        flag = answer.get("flags", {}).get(key)
        if answer.get("errorsWhileComputingFlags") or flag is None or flag.get("failed"):
            failed.append(uuid)
        elif flag["enabled"] != wanted(properties):
            wrong.append(uuid)
    return wrong, failed


def main(output):
    side = Side(json.loads(pathlib.Path(os.environ["REFERENCE_CREDENTIALS"]).read_text()))
    people, address = {}, f"{side.project}/persons/?limit=1000"
    while address:
        page = side.call("GET", address, headers={"Authorization": f"Bearer {side.key}"})
        people.update({person["uuid"]: person for person in page["results"] if person["distinct_ids"]})
        address = page.get("next")

    def ask(person):
        # The id as `migrate verify` asks: as the device too, without one from before login.
        name = person["distinct_ids"][0]
        return side.call("POST", f"{side.base}/flags/?v=2", {
            "token": side.token, "distinct_id": name, "$device_id": name, "geoip_disable": True})

    with concurrent.futures.ThreadPoolExecutor(4) as pool:
        answers = dict(zip(people, pool.map(ask, people.values())))
    persons = {uuid: person["properties"] for uuid, person in people.items()}
    pathlib.Path(output).write_text(json.dumps({"persons": persons, "answers": answers}, ensure_ascii=False))
    wrong, failed = judge(persons, answers)
    inside = [uuid for uuid in persons if wanted(persons[uuid])]
    print(f"{len(persons)} persons asked, {len(inside)} in the cohort, {len(wrong)} wrong, {len(failed)} with errors")
    print("reasons:", dict(collections.Counter(
        json.dumps(answer.get("flags", {}).get("u_cohort", {}).get("reason", {}).get("code")) for answer in answers.values())))
    for uuid in [*inside[:3], *[uuid for uuid in persons if uuid not in inside][:3], *wrong[:3], *failed[:3]]:
        print(uuid, persons[uuid].get("plan"), json.dumps(answers[uuid].get("flags", {}).get("u_cohort"), ensure_ascii=False))
    return 1 if wrong or failed or not inside else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1]))
