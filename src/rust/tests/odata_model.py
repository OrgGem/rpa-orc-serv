"""Extract the public JSON CSDL for the ported routes from a 23.4 /odata/$metadata capture."""

import argparse
import json
from pathlib import Path


NS = "UiPath.Server.Configuration.OData"
ENTITIES = ("Releases", "QueueDefinitions", "Assets", "QueueItems", "Queues", "Jobs")
FIELDS = {
    "Jobs": """Id Key StartTime EndTime State JobPriority SpecificPriorityValue SourceType BatchExecutionKey
               Info CreationTime StartingScheduleId ReleaseName Type InputArguments OutputArguments HostMachineName
               PersistenceId ResumeVersion StopStrategy RuntimeType RequiresUserInteraction ReleaseVersionId
               EntryPointPath OrganizationUnitId OrganizationUnitFullyQualifiedName Reference ProcessType
               ProfilingOptions ResumeOnSameContext LocalSystemAccount MaxExpectedRunningTimeSeconds""",
    "Releases": """Id Key Name Description ProcessKey ProcessVersion EnvironmentId EnvironmentName EntryPointId
                   ProcessType SupportsMultipleEntryPoints RequiresUserInteraction IsAttended AutomationHubIdeaUrl
                   AutoUpdate JobPriority SpecificPriorityValue OrganizationUnitId OrganizationUnitFullyQualifiedName
                   TargetFramework RobotSize RemoteControlAccess LastModificationTime LastModifierUserId
                   CreationTime CreatorUserId""",
}
OPERATIONS = {
    NS: {"StartJobs": "Jobs", "StopJobs": "Jobs", "StopJob": "Jobs", "GetFiltered": "Assets",
         "ShareToFolders": "Assets", "GetFoldersForAsset": "Assets"},
    "UiPathODataSvc": {"AddQueueItem": "Queues"},
}


def native_model(original):
    container_name = original["$EntityContainer"]
    namespace, name = container_name.rsplit(".", 1)
    source = original[namespace][name]
    container = {"$Kind": "EntityContainer"}
    output = {"$Version": original["$Version"], "$EntityContainer": container_name, namespace: {name: container}}
    fields = {source[entity]["$Type"]: set(names.split()) for entity, names in FIELDS.items()}
    pending = set()

    def referenced(node):
        if isinstance(node, dict):
            for key, value in node.items():
                if key in ("$Type", "$BaseType") and not value.startswith("Edm."):
                    pending.add(value)
                else:
                    referenced(value)
        elif isinstance(node, list):
            for value in node:
                referenced(value)

    for entity in ENTITIES:
        declaration = {k: v for k, v in source[entity].items() if k in ("$Collection", "$Type")}
        container[entity] = declaration
        referenced(declaration)
    for ns, descriptors in OPERATIONS.items():
        for operation, entity in descriptors.items():
            bound = [op for op in original[ns][operation] if op["$Parameter"][0]["$Type"] == source[entity]["$Type"]]
            if len(bound) != 1:
                raise ValueError(f"Expected one {operation} bound to {entity}")
            output.setdefault(ns, {})[operation] = bound
            referenced(bound)

    while pending:
        full_name = min(pending)
        pending.remove(full_name)
        ns, short = full_name.rsplit(".", 1)
        members = output.setdefault(ns, {})
        if short in members:
            continue
        declaration = original[ns][short]
        selected = fields.get(full_name)
        if selected and not selected.issubset(declaration):
            raise ValueError(f"Unknown properties of {short}: {selected.difference(declaration)}")
        members[short] = {k: v for k, v in declaration.items()
                          if (k.startswith("$") or selected is None or k in selected)
                          and not (isinstance(v, dict) and v.get("$Kind") == "NavigationProperty")}
        referenced(members[short])
    return output


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("capture", type=Path, help="JSON CSDL captured from the reference 23.4 deployment")
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    model = native_model(json.loads(args.capture.read_bytes()))
    args.output.write_text(json.dumps(model, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
