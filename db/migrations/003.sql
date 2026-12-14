UPDATE media_items SET payload=json_set(payload,'$.value.provenance',json_object('LocalFile',json_object('name',''))) WHERE json_extract(payload,'$.value.provenance.LocalFile') IS NULL;
DELETE FROM jobs WHERE json_extract(payload,'$.value.request.Import') IS NOT NULL AND json_extract(payload,'$.value.request.Import.selection.LocalFile') IS NULL;
PRAGMA user_version=3;
