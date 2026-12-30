# A campaign link shows JSON to visitors

Some visitors to /go/:code see the API response instead of the usual redirect page. Marketing recently started appending tracking parameters. The API client still needs its JSON mode, sometimes alongside those parameters.

Only an actual format=json query pair should opt in. Use literal case-sensitive pairs separated by &, with any exact match winning. Keep the rest of the resolver behavior intact. No URL decoding or live server needed.
