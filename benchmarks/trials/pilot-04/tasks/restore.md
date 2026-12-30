# Data disappears after an import

After a bad restore the dashboard still looked healthy. Saving another item then wiped part of the imported data. The file parsed as JSON. We suspect the restored collection shapes or incomplete rows.

Treat a malformed collection as a store error, even when the current operation uses the other collection. A present collection must be an array of objects with usable nonblank string identity and target data (link code and url, paste slug_id and content). Do not drop bad rows silently. Preserve the app's tolerant handling of absent collections, optional fields, empty stores and new installations.
