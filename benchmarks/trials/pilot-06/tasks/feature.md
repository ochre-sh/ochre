Add express service across the shipping pipeline. Keep two-field rows and legacy output unchanged. Also accept ID|weight|standard and ID|weight|express. Trim service whitespace but require exact lowercase words. Skip invalid rows, including extra or empty fields. All prior validation still applies.

Expose Parcel.express as Bool defaulting to false for old constructors. decode must populate it. cents and label must work independently on constructed parcels. Express adds 50 cents per started block of 5 weight units, capped at 300 extra per parcel. Express labels use ID!:cents. Standard labels are unchanged.

In manifest, keep every valid row in order including repeats. If any express parcels were accepted, insert express:COUNT immediately before total:SUM, with the usual semicolon separators. SUM includes all charges. Keep the work in the existing model, input, rates, output and batch modules and preserve the public functions.
