# NIST parts in golf

Five parts that NIST published as STEP files, each modelled in golf. An agent rebuilt each shape
from measurements of NIST's STEP file. Each module in `src/nist/` has a `build()` that returns the
part. The modules are changed versions of NIST's designs, not copies of NIST's files.

| Module                   | Part                                          | Source                                                                                                                                                                  | Match to the STEP file |
| ------------------------ | --------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------- |
| `ctc_04.py`              | CTC 4, a tapered cover plate with a boss      | [NIST MBE PMI test cases](https://www.nist.gov/document/nist-pmi-step-files)                                                                                            | 5e-5                   |
| `ctc_01.py`              | CTC 1, a footed plate with a hex boss         | [NIST MBE PMI test cases](https://www.nist.gov/document/nist-pmi-step-files)                                                                                            | 4e-5                   |
| `allied_part03.py`       | Allied-Signal part 3, a connector housing     | [NIST EDMR](https://github.com/usnistgov/engineering-design-models/tree/dc4ed1c352bfa7fa0976c6abc6074a7a40aa1d5a/models/Allied-Signal/part03)                           | 5e-5                   |
| `allied_part11.py`       | Allied-Signal part 11, a pocketed cover plate | [NIST EDMR](https://github.com/usnistgov/engineering-design-models/tree/dc4ed1c352bfa7fa0976c6abc6074a7a40aa1d5a/models/Allied-Signal/part11)                           | 1e-5                   |
| `spectrometer_flange.py` | Spectrometer flange (part 201-11)             | [NIST EDMR](https://github.com/usnistgov/engineering-design-models/tree/dc4ed1c352bfa7fa0976c6abc6074a7a40aa1d5a/models/NIST/Manfred_Osti/spectrometer/flange_pt201_11) | 3e-5                   |

The match is the largest relative error of the part's volume, area, centre and bounding box against
those of NIST's STEP file. `features.py` has the holes, pockets and slots that the parts share, and
`logo.py` the NIST logo that CTC 1 and CTC 4 have engraved on them. The three EDMR parts were drawn
in inches, so their sizes are written with `inch` and `thou` (thousandths of an inch) from
`features.py`, which give millimetres.

```sh
uv run golf build nist.ctc_01:build
uv run golf export step --model build/ctc_01 --out build/exports/ctc_01.step
```

## NIST MBE PMI test cases (CTC 1, CTC 4)

From NIST's
[MBE PMI Validation and Conformance Testing](https://www.nist.gov/ctl/smart-connected-systems-division/smart-connected-manufacturing-systems-group/mbe-pmi-0)
page:

> The test cases, CAD models, and STEP files can be used without any restrictions. Their use in
> other software or hardware products does not imply a recommendation or endorsement of those
> products by NIST. We would appreciate acknowledgement if any of the test cases, CAD models, STEP
> files, or screenshots of the models are used, however, the use of the NIST logo seen at the top of
> this page is not allowed in promotional materials.

The modules here leave out the test cases' PMI.

## NIST Engineering Design Model Repository (Allied-Signal parts 3 and 11, spectrometer flange)

The notice and disclaimer of warranty from the repository's
[LICENSE.md](https://github.com/usnistgov/engineering-design-models/blob/dc4ed1c352bfa7fa0976c6abc6074a7a40aa1d5a/LICENSE.md):

> This software was developed by employees of the National Institute of Standards and Technology
> (NIST), an agency of the Federal Government. Pursuant to Title 17, United States Code Section 105,
> works of NIST employees are not subject to copyright protection in the United States and are
> considered to be in the public domain. Permission to freely use, copy, modify, and distribute this
> software and its documentation without fee is hereby granted, provided that this notice and
> disclaimer of warranty appears in all copies.
>
> THE SOFTWARE IS PROVIDED 'AS IS' WITHOUT ANY WARRANTY OF ANY KIND, EITHER EXPRESSED, IMPLIED, OR
> STATUTORY, INCLUDING, BUT NOT LIMITED TO, ANY WARRANTY THAT THE SOFTWARE WILL CONFORM TO
> SPECIFICATIONS, ANY IMPLIED WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE, AND
> FREEDOM FROM INFRINGEMENT, AND ANY WARRANTY THAT THE DOCUMENTATION WILL CONFORM TO THE SOFTWARE,
> OR ANY WARRANTY THAT THE SOFTWARE WILL BE ERROR FREE. IN NO EVENT SHALL NIST BE LIABLE FOR ANY
> DAMAGES, INCLUDING, BUT NOT LIMITED TO, DIRECT, INDIRECT, SPECIAL OR CONSEQUENTIAL DAMAGES,
> ARISING OUT OF, RESULTING FROM, OR IN ANY WAY CONNECTED WITH THIS SOFTWARE, WHETHER OR NOT BASED
> UPON WARRANTY, CONTRACT, TORT, OR OTHERWISE, WHETHER OR NOT INJURY WAS SUSTAINED BY PERSONS OR
> PROPERTY OR OTHERWISE, AND WHETHER OR NOT LOSS WAS SUSTAINED FROM, OR AROSE OUT OF THE RESULTS OF,
> OR USE OF, THE SOFTWARE OR SERVICES PROVIDED HEREUNDER.
