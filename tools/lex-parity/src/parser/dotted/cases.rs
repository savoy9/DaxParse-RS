// v1.0.1 eval on the exact seeded source, then on its equal-width control:
// replace the first digit after the indicated dot with X. See docs/v1.0.1-spec.md.
use super::{Case, Snapshot};
use dax_core::{SourceKind::*, TokenKind::*};

pub(super) const CASES: &[Case] = &[
    Case {
        id: "fuzz-46",
        source: "CALCU1.5LATE([R?evenue], 'Date'[Year' = 2026)",
        kind: Expression,
        leading_equals: true,
        split: (6, 2, IdentifierToken, 4),
        baseline: Snapshot {
            tree: "0 3000 0 45 CONTAINS_RECOVERY DIAGNOSTICS
1 2200 0 6
2 250 0 6
1 301 45 0 DIAGNOSTICS
2 4000 6 39 RECOVERY CONTAINS_RECOVERY DIAGNOSTICS
3 201 6 2
3 250 8 4
3 1 12 1
3 252 13 10
3 5 23 1
3 251 25 6
3 252 31 14 DIAGNOSTICS
",
            diagnostics: &[("DAXP1006", 3, 6, 39), ("DAXL1004", 3, 31, 14)],
        },
        control: Snapshot {
            tree: "0 3000 0 45 CONTAINS_RECOVERY DIAGNOSTICS
1 2004 0 45 CONTAINS_RECOVERY DIAGNOSTICS
2 2204 0 12
3 2200 0 6
4 250 0 6
3 6 6 1
3 2200 7 5
4 250 7 5
2 2300 12 33 CONTAINS_RECOVERY DIAGNOSTICS
3 1 12 1
3 2301 13 10
4 2202 13 10
5 252 13 10
3 5 23 1
3 2301 25 20 DIAGNOSTICS
4 2203 25 20 DIAGNOSTICS
5 2201 25 6
6 251 25 6
5 2202 31 14 DIAGNOSTICS
6 252 31 14 DIAGNOSTICS
3 2 45 0 MISSING DIAGNOSTICS
1 301 45 0
",
            diagnostics: &[("DAXL1004", 3, 31, 14), ("DAXP1002", 3, 45, 0)],
        },
    },
    Case {
        id: "fuzz-4978",
        source: "NOT(ISBLA.5NK([뚊x]))氹]&& -2 ^ 2 <> 2 ^ -3",
        kind: Expression,
        leading_equals: false,
        split: (9, 2, IdentifierToken, 2),
        baseline: Snapshot {
            tree: "0 3000 0 41 CONTAINS_RECOVERY DIAGNOSTICS
1 2001 0 19 CONTAINS_RECOVERY DIAGNOSTICS
2 1020 0 3
2 2000 3 16 CONTAINS_RECOVERY DIAGNOSTICS
3 1 3 1
3 2200 4 5
4 250 4 5
3 2 18 1 DIAGNOSTICS
4 4000 9 9 RECOVERY CONTAINS_RECOVERY
5 201 9 2
5 250 11 2
5 1 13 1
5 252 14 4
1 301 41 0 DIAGNOSTICS
2 4000 19 22 RECOVERY CONTAINS_RECOVERY DIAGNOSTICS
3 2 19 1
3 300 20 1 DIAGNOSTICS
3 300 21 1 DIAGNOSTICS
3 113 22 2
3 101 25 1
3 200 26 1
3 104 28 1
3 200 30 1
3 108 32 2
3 200 35 1
3 104 37 1
3 101 39 1
3 200 40 1
",
            diagnostics: &[
                ("DAXP1005", 3, 9, 9),
                ("DAXP1006", 3, 19, 22),
                ("DAXL1001", 3, 20, 1),
                ("DAXL1001", 3, 21, 1),
            ],
        },
        control: Snapshot {
            tree: "0 3000 0 41 CONTAINS_RECOVERY DIAGNOSTICS
1 2001 0 20
2 1020 0 3
2 2000 3 17
3 1 3 1
3 2004 4 15
4 2204 4 9
5 2200 4 5
6 250 4 5
5 6 9 1
5 2200 10 3
6 250 10 3
4 2300 13 6
5 1 13 1
5 2301 14 4
6 2202 14 4
7 252 14 4
5 2 18 1
3 2 19 1
1 301 41 0 DIAGNOSTICS
2 4000 20 21 RECOVERY CONTAINS_RECOVERY DIAGNOSTICS
3 300 20 1 DIAGNOSTICS
3 300 21 1 DIAGNOSTICS
3 113 22 2
3 101 25 1
3 200 26 1
3 104 28 1
3 200 30 1
3 108 32 2
3 200 35 1
3 104 37 1
3 101 39 1
3 200 40 1
",
            diagnostics: &[
                ("DAXP1006", 3, 20, 21),
                ("DAXL1001", 3, 20, 1),
                ("DAXL1001", 3, 21, 1),
            ],
        },
    },
    Case {
        id: "fuzz-6736",
        source: "INFO.2I=>EW.MEASUR@S()",
        kind: Expression,
        leading_equals: false,
        split: (4, 2, IdentifierToken, 1),
        baseline: Snapshot {
            tree: "0 3000 0 22 CONTAINS_RECOVERY DIAGNOSTICS
1 2200 0 4
2 250 0 4
1 301 22 0 DIAGNOSTICS
2 4000 4 18 RECOVERY CONTAINS_RECOVERY
3 201 4 2
3 250 6 1
3 115 7 2
3 250 9 2
3 6 11 1
3 250 12 6
3 7 18 1
3 250 19 1
3 1 20 1
3 2 21 1
",
            diagnostics: &[("DAXP1006", 3, 4, 18)],
        },
        control: Snapshot {
            tree: "0 3000 0 22 CONTAINS_RECOVERY DIAGNOSTICS
1 2204 0 7 DIAGNOSTICS
2 2200 0 4
3 250 0 4
2 6 4 1
2 2200 5 2
3 250 5 2
1 301 22 0 DIAGNOSTICS
2 4000 7 15 RECOVERY CONTAINS_RECOVERY
3 115 7 2
3 250 9 2
3 6 11 1
3 250 12 6
3 7 18 1
3 250 19 1
3 1 20 1
3 2 21 1
",
            diagnostics: &[("DAXP1040", 3, 0, 7), ("DAXP1006", 3, 7, 15)],
        },
    },
    Case {
        id: "fuzz-6935",
        source: "TOTAL1.5INFO.VIEW='O''B'/* c */%/<>?",
        kind: Expression,
        leading_equals: true,
        split: (6, 2, IdentifierToken, 4),
        baseline: Snapshot {
            tree: "0 3000 0 36 CONTAINS_RECOVERY DIAGNOSTICS
1 2200 0 6
2 250 0 6
1 301 36 0 DIAGNOSTICS
2 4000 6 30 RECOVERY CONTAINS_RECOVERY DIAGNOSTICS
3 201 6 2
3 250 8 4
3 6 12 1
3 250 13 4
3 106 17 1
3 251 18 6
3 300 31 1 DIAGNOSTICS
3 103 32 1
3 108 33 2
3 300 35 1 DIAGNOSTICS
",
            diagnostics: &[
                ("DAXP1006", 3, 6, 30),
                ("DAXL1001", 3, 31, 1),
                ("DAXL1001", 3, 35, 1),
            ],
        },
        control: Snapshot {
            tree: "0 3000 0 36 CONTAINS_RECOVERY DIAGNOSTICS
1 2002 0 31 DIAGNOSTICS
2 2204 0 17 DIAGNOSTICS
3 2200 0 6
4 250 0 6
3 6 6 1
3 2200 7 5
4 250 7 5
3 6 12 1
3 2200 13 4
4 250 13 4
2 106 17 1
2 2201 18 13
3 251 18 6
1 301 36 0 DIAGNOSTICS
2 4000 31 5 RECOVERY CONTAINS_RECOVERY DIAGNOSTICS
3 300 31 1 DIAGNOSTICS
3 103 32 1
3 108 33 2
3 300 35 1 DIAGNOSTICS
",
            diagnostics: &[
                ("DAXP1040", 3, 0, 17),
                ("DAXP1006", 3, 31, 5),
                ("DAXL1001", 3, 31, 1),
                ("DAXL1001", 3, 35, 1),
            ],
        },
    },
    Case {
        id: "fuzz-7592",
        source: "?{DEFINESUM.5TOTAL%\"str\"\\",
        kind: Expression,
        leading_equals: false,
        split: (11, 2, TotalKeyword, 5),
        baseline: Snapshot {
            tree: "0 3000 0 25 CONTAINS_RECOVERY DIAGNOSTICS
1 2500 0 11 CONTAINS_RECOVERY DIAGNOSTICS
2 3 1 1 DIAGNOSTICS
3 4000 0 1 RECOVERY CONTAINS_RECOVERY DIAGNOSTICS
4 300 0 1 DIAGNOSTICS
2 2200 2 9
3 250 2 9
2 4 11 0 MISSING DIAGNOSTICS
1 301 25 0 DIAGNOSTICS
2 4000 11 14 RECOVERY CONTAINS_RECOVERY DIAGNOSTICS
3 201 11 2
3 1017 13 5
3 300 18 1 DIAGNOSTICS
3 204 19 5
3 300 24 1 DIAGNOSTICS
",
            diagnostics: &[
                ("DAXL1001", 3, 0, 1),
                ("DAXP1003", 3, 11, 0),
                ("DAXP1005", 3, 11, 14),
                ("DAXL1001", 3, 18, 1),
                ("DAXL1001", 3, 24, 1),
            ],
        },
        control: Snapshot {
            tree: "0 3000 0 25 CONTAINS_RECOVERY DIAGNOSTICS
1 2500 0 18 CONTAINS_RECOVERY DIAGNOSTICS
2 3 1 1 DIAGNOSTICS
3 4000 0 1 RECOVERY CONTAINS_RECOVERY DIAGNOSTICS
4 300 0 1 DIAGNOSTICS
2 2204 2 16 DIAGNOSTICS
3 2200 2 9
4 250 2 9
3 6 11 1
3 2200 12 6
4 250 12 6
2 4 18 0 MISSING DIAGNOSTICS
1 301 25 0 DIAGNOSTICS
2 4000 18 7 RECOVERY CONTAINS_RECOVERY DIAGNOSTICS
3 300 18 1 DIAGNOSTICS
3 204 19 5
3 300 24 1 DIAGNOSTICS
",
            diagnostics: &[
                ("DAXL1001", 3, 0, 1),
                ("DAXP1040", 3, 2, 16),
                ("DAXP1003", 3, 18, 0),
                ("DAXP1005", 3, 18, 7),
                ("DAXL1001", 3, 18, 1),
                ("DAXL1001", 3, 24, 1),
            ],
        },
    },
    Case {
        id: "fuzz-9919",
        source: "NOT(ISBL.5ANK([x])) %& -2 ^ 2 <> 2 ^ -3",
        kind: Expression,
        leading_equals: false,
        split: (8, 2, IdentifierToken, 3),
        baseline: Snapshot {
            tree: "0 3000 0 39 CONTAINS_RECOVERY DIAGNOSTICS
1 2001 0 18 CONTAINS_RECOVERY DIAGNOSTICS
2 1020 0 3
2 2000 3 15 CONTAINS_RECOVERY DIAGNOSTICS
3 1 3 1
3 2200 4 4
4 250 4 4
3 2 17 1 DIAGNOSTICS
4 4000 8 9 RECOVERY CONTAINS_RECOVERY
5 201 8 2
5 250 10 3
5 1 13 1
5 252 14 3
1 301 39 0 DIAGNOSTICS
2 4000 18 21 RECOVERY CONTAINS_RECOVERY DIAGNOSTICS
3 2 18 1
3 300 20 1 DIAGNOSTICS
3 105 21 1
3 101 23 1
3 200 24 1
3 104 26 1
3 200 28 1
3 108 30 2
3 200 33 1
3 104 35 1
3 101 37 1
3 200 38 1
",
            diagnostics: &[
                ("DAXP1005", 3, 8, 9),
                ("DAXP1006", 3, 18, 21),
                ("DAXL1001", 3, 20, 1),
            ],
        },
        control: Snapshot {
            tree: "0 3000 0 39 CONTAINS_RECOVERY DIAGNOSTICS
1 2001 0 20
2 1020 0 3
2 2000 3 17
3 1 3 1
3 2004 4 14
4 2204 4 9
5 2200 4 4
6 250 4 4
5 6 8 1
5 2200 9 4
6 250 9 4
4 2300 13 5
5 1 13 1
5 2301 14 3
6 2202 14 3
7 252 14 3
5 2 17 1
3 2 18 1
1 301 39 0 DIAGNOSTICS
2 4000 20 19 RECOVERY CONTAINS_RECOVERY DIAGNOSTICS
3 300 20 1 DIAGNOSTICS
3 105 21 1
3 101 23 1
3 200 24 1
3 104 26 1
3 200 28 1
3 108 30 2
3 200 33 1
3 104 35 1
3 101 37 1
3 200 38 1
",
            diagnostics: &[("DAXP1006", 3, 20, 19), ("DAXL1001", 3, 20, 1)],
        },
    },
    Case {
        id: "fuzz-10432",
        source: "INFO.1VIEW.MEASlRES\")",
        kind: Expression,
        leading_equals: true,
        split: (4, 2, IdentifierToken, 4),
        baseline: Snapshot {
            tree: "0 3000 0 21 CONTAINS_RECOVERY DIAGNOSTICS
1 2200 0 4
2 250 0 4
1 301 21 0 DIAGNOSTICS
2 4000 4 17 RECOVERY CONTAINS_RECOVERY DIAGNOSTICS
3 201 4 2
3 250 6 4
3 6 10 1
3 250 11 8
3 204 19 2 DIAGNOSTICS
",
            diagnostics: &[("DAXP1006", 3, 4, 17), ("DAXL1002", 3, 19, 2)],
        },
        control: Snapshot {
            tree: "0 3000 0 21 CONTAINS_RECOVERY DIAGNOSTICS
1 2204 0 19 DIAGNOSTICS
2 2200 0 4
3 250 0 4
2 6 4 1
2 2200 5 5
3 250 5 5
2 6 10 1
2 2200 11 8
3 250 11 8
1 301 21 0 DIAGNOSTICS
2 4000 19 2 RECOVERY CONTAINS_RECOVERY DIAGNOSTICS
3 204 19 2 DIAGNOSTICS
",
            diagnostics: &[
                ("DAXP1040", 3, 0, 19),
                ("DAXP1006", 3, 19, 2),
                ("DAXL1002", 3, 19, 2),
            ],
        },
    },
    Case {
        id: "fuzz-10670",
        source: "\\&%!SUM.TOTAL1E51.5INFO.VIEW",
        kind: Expression,
        leading_equals: true,
        split: (17, 2, IdentifierToken, 4),
        baseline: Snapshot {
            tree: "0 3000 0 28 CONTAINS_RECOVERY DIAGNOSTICS
1 2204 0 17 CONTAINS_RECOVERY DIAGNOSTICS
2 2200 0 7 CONTAINS_RECOVERY DIAGNOSTICS
3 250 4 3 DIAGNOSTICS
4 4000 0 4 RECOVERY CONTAINS_RECOVERY DIAGNOSTICS
5 300 0 1 DIAGNOSTICS
5 105 1 1
5 300 2 1 DIAGNOSTICS
5 300 3 1 DIAGNOSTICS
2 6 7 1
2 2200 8 9
3 250 8 9
1 301 28 0 DIAGNOSTICS
2 4000 17 11 RECOVERY CONTAINS_RECOVERY
3 201 17 2
3 250 19 4
3 6 23 1
3 250 24 4
",
            diagnostics: &[
                ("DAXP1005", 3, 0, 4),
                ("DAXL1001", 3, 0, 1),
                ("DAXL1001", 3, 2, 1),
                ("DAXL1001", 3, 3, 1),
                ("DAXP1040", 3, 4, 13),
                ("DAXP1006", 3, 17, 11),
            ],
        },
        control: Snapshot {
            tree: "0 3000 0 28 CONTAINS_RECOVERY DIAGNOSTICS
1 2204 0 28 CONTAINS_RECOVERY DIAGNOSTICS
2 2200 0 7 CONTAINS_RECOVERY DIAGNOSTICS
3 250 4 3 DIAGNOSTICS
4 4000 0 4 RECOVERY CONTAINS_RECOVERY DIAGNOSTICS
5 300 0 1 DIAGNOSTICS
5 105 1 1
5 300 2 1 DIAGNOSTICS
5 300 3 1 DIAGNOSTICS
2 6 7 1
2 2200 8 9
3 250 8 9
2 6 17 1
2 2200 18 5
3 250 18 5
2 6 23 1
2 2200 24 4
3 250 24 4
1 301 28 0
",
            diagnostics: &[
                ("DAXP1005", 3, 0, 4),
                ("DAXL1001", 3, 0, 1),
                ("DAXL1001", 3, 2, 1),
                ("DAXL1001", 3, 3, 1),
                ("DAXP1040", 3, 4, 24),
            ],
        },
    },
    Case {
        id: "fuzz-10931",
        source: ">=.51E5+SUM.5RETURN",
        kind: Expression,
        leading_equals: true,
        split: (11, 2, ReturnKeyword, 6),
        baseline: Snapshot {
            tree: "0 3000 0 19 CONTAINS_RECOVERY DIAGNOSTICS
1 2002 0 11 CONTAINS_RECOVERY DIAGNOSTICS
2 2005 0 7 CONTAINS_RECOVERY DIAGNOSTICS
3 202 2 5 DIAGNOSTICS
4 4000 0 2 RECOVERY CONTAINS_RECOVERY
5 112 0 2
2 100 7 1
2 2200 8 3
3 250 8 3
1 301 19 0 DIAGNOSTICS
2 4000 11 8 RECOVERY CONTAINS_RECOVERY
3 201 11 2
3 1007 13 6
",
            diagnostics: &[("DAXP1005", 3, 0, 2), ("DAXP1006", 3, 11, 8)],
        },
        control: Snapshot {
            tree: "0 3000 0 19 CONTAINS_RECOVERY DIAGNOSTICS
1 2002 0 19 CONTAINS_RECOVERY DIAGNOSTICS
2 2005 0 7 CONTAINS_RECOVERY DIAGNOSTICS
3 202 2 5 DIAGNOSTICS
4 4000 0 2 RECOVERY CONTAINS_RECOVERY
5 112 0 2
2 100 7 1
2 2204 8 11 DIAGNOSTICS
3 2200 8 3
4 250 8 3
3 6 11 1
3 2200 12 7
4 250 12 7
1 301 19 0
",
            diagnostics: &[("DAXP1005", 3, 0, 2), ("DAXP1040", 3, 8, 11)],
        },
    },
    Case {
        id: "fuzz-11960",
        source: "..5RETURN\r\n\"a\"\"b\"[Col]\"open>=1E5",
        kind: Expression,
        leading_equals: true,
        split: (1, 2, ReturnKeyword, 6),
        baseline: Snapshot {
            tree: "0 3000 0 32 CONTAINS_RECOVERY DIAGNOSTICS
1 2204 0 1 CONTAINS_RECOVERY DIAGNOSTICS
2 2200 0 0 CONTAINS_RECOVERY DIAGNOSTICS
3 250 0 0 MISSING DIAGNOSTICS
2 6 0 1
2 2200 1 0 CONTAINS_RECOVERY DIAGNOSTICS
3 250 1 0 MISSING DIAGNOSTICS
1 301 32 0 DIAGNOSTICS
2 4000 1 31 RECOVERY CONTAINS_RECOVERY DIAGNOSTICS
3 201 1 2
3 1007 3 6
3 204 11 6
3 252 17 5
3 204 22 10 DIAGNOSTICS
",
            diagnostics: &[
                ("DAXP1040", 3, 0, 1),
                ("DAXP1041", 3, 0, 0),
                ("DAXP1041", 3, 1, 0),
                ("DAXP1006", 3, 1, 31),
                ("DAXL1002", 3, 22, 10),
            ],
        },
        control: Snapshot {
            tree: "0 3000 0 32 CONTAINS_RECOVERY DIAGNOSTICS
1 2204 0 11 CONTAINS_RECOVERY DIAGNOSTICS
2 2200 0 0 CONTAINS_RECOVERY DIAGNOSTICS
3 250 0 0 MISSING DIAGNOSTICS
2 6 0 1
2 2200 1 0 CONTAINS_RECOVERY DIAGNOSTICS
3 250 1 0 MISSING DIAGNOSTICS
2 6 1 1
2 2200 2 9
3 250 2 7
1 301 32 0 DIAGNOSTICS
2 4000 11 21 RECOVERY CONTAINS_RECOVERY DIAGNOSTICS
3 204 11 6
3 252 17 5
3 204 22 10 DIAGNOSTICS
",
            diagnostics: &[
                ("DAXP1040", 3, 0, 9),
                ("DAXP1041", 3, 0, 0),
                ("DAXP1041", 3, 1, 0),
                ("DAXP1006", 3, 11, 21),
                ("DAXL1002", 3, 22, 10),
            ],
        },
    },
    Case {
        id: "fuzz-11996",
        source: "<TOTAL1.50xFF",
        kind: Expression,
        leading_equals: true,
        split: (7, 3, IdentifierToken, 3),
        baseline: Snapshot {
            tree: "0 3000 0 13 CONTAINS_RECOVERY DIAGNOSTICS
1 2200 0 7 CONTAINS_RECOVERY DIAGNOSTICS
2 250 1 6 DIAGNOSTICS
3 4000 0 1 RECOVERY CONTAINS_RECOVERY
4 109 0 1
1 301 13 0 DIAGNOSTICS
2 4000 7 6 RECOVERY CONTAINS_RECOVERY
3 201 7 3
3 250 10 3
",
            diagnostics: &[("DAXP1005", 3, 0, 1), ("DAXP1006", 3, 7, 6)],
        },
        control: Snapshot {
            tree: "0 3000 0 13 CONTAINS_RECOVERY DIAGNOSTICS
1 2204 0 13 CONTAINS_RECOVERY DIAGNOSTICS
2 2200 0 7 CONTAINS_RECOVERY DIAGNOSTICS
3 250 1 6 DIAGNOSTICS
4 4000 0 1 RECOVERY CONTAINS_RECOVERY
5 109 0 1
2 6 7 1
2 2200 8 5
3 250 8 5
1 301 13 0
",
            diagnostics: &[("DAXP1005", 3, 0, 1), ("DAXP1040", 3, 1, 12)],
        },
    },
    Case {
        id: "fuzz-12077",
        source: "RETURNDEFINE1.5DEFINEdt\"2026-07-23\"1E5 ?0xFF<>/* open",
        kind: Expression,
        leading_equals: false,
        split: (13, 2, IdentifierToken, 8),
        baseline: Snapshot {
            tree: "0 3000 0 53 CONTAINS_RECOVERY DIAGNOSTICS
1 2200 0 13
2 250 0 13
1 301 53 0 DIAGNOSTICS
2 4000 13 40 RECOVERY CONTAINS_RECOVERY DIAGNOSTICS
3 201 13 2
3 250 15 8
3 204 23 12
3 202 35 3
3 300 39 1 DIAGNOSTICS
3 200 40 1
3 250 41 3
3 108 44 2 DIAGNOSTICS
",
            diagnostics: &[
                ("DAXP1006", 3, 13, 33),
                ("DAXL1001", 3, 39, 1),
                ("DAXL1006", 3, 46, 7),
            ],
        },
        control: Snapshot {
            tree: "0 3000 0 53 CONTAINS_RECOVERY DIAGNOSTICS
1 2204 0 23 DIAGNOSTICS
2 2200 0 13
3 250 0 13
2 6 13 1
2 2200 14 9
3 250 14 9
1 301 53 0 DIAGNOSTICS
2 4000 23 30 RECOVERY CONTAINS_RECOVERY DIAGNOSTICS
3 204 23 12
3 202 35 3
3 300 39 1 DIAGNOSTICS
3 200 40 1
3 250 41 3
3 108 44 2 DIAGNOSTICS
",
            diagnostics: &[
                ("DAXP1040", 3, 0, 23),
                ("DAXP1006", 3, 23, 23),
                ("DAXL1001", 3, 39, 1),
                ("DAXL1006", 3, 46, 7),
            ],
        },
    },
    Case {
        id: "fuzz-14206",
        source: "INFO.*IEW..5MEASURES()",
        kind: Expression,
        leading_equals: true,
        split: (10, 2, IdentifierToken, 8),
        baseline: Snapshot {
            tree: "0 3000 0 22 CONTAINS_RECOVERY DIAGNOSTICS
1 2002 0 10 CONTAINS_RECOVERY DIAGNOSTICS
2 2204 0 5 CONTAINS_RECOVERY DIAGNOSTICS
3 2200 0 4
4 250 0 4
3 6 4 1
3 2200 5 0 CONTAINS_RECOVERY DIAGNOSTICS
4 250 5 0 MISSING DIAGNOSTICS
2 102 5 1
2 2204 6 4 CONTAINS_RECOVERY DIAGNOSTICS
3 2200 6 3
4 250 6 3
3 6 9 1
3 2200 10 0 CONTAINS_RECOVERY DIAGNOSTICS
4 250 10 0 MISSING DIAGNOSTICS
1 301 22 0 DIAGNOSTICS
2 4000 10 12 RECOVERY CONTAINS_RECOVERY
3 201 10 2
3 250 12 8
3 1 20 1
3 2 21 1
",
            diagnostics: &[
                ("DAXP1040", 3, 0, 5),
                ("DAXP1041", 3, 5, 0),
                ("DAXP1040", 3, 6, 4),
                ("DAXP1041", 3, 10, 0),
                ("DAXP1006", 3, 10, 12),
            ],
        },
        control: Snapshot {
            tree: "0 3000 0 22 CONTAINS_RECOVERY DIAGNOSTICS
1 2002 0 22 CONTAINS_RECOVERY DIAGNOSTICS
2 2204 0 5 CONTAINS_RECOVERY DIAGNOSTICS
3 2200 0 4
4 250 0 4
3 6 4 1
3 2200 5 0 CONTAINS_RECOVERY DIAGNOSTICS
4 250 5 0 MISSING DIAGNOSTICS
2 102 5 1
2 2004 6 16 CONTAINS_RECOVERY DIAGNOSTICS
3 2204 6 14 CONTAINS_RECOVERY DIAGNOSTICS
4 2200 6 3
5 250 6 3
4 6 9 1
4 2200 10 0 CONTAINS_RECOVERY DIAGNOSTICS
5 250 10 0 MISSING DIAGNOSTICS
4 6 10 1
4 2200 11 9
5 250 11 9
3 2300 20 2
4 1 20 1
4 2 21 1
1 301 22 0
",
            diagnostics: &[
                ("DAXP1040", 3, 0, 5),
                ("DAXP1041", 3, 5, 0),
                ("DAXP1041", 3, 10, 0),
            ],
        },
    },
    Case {
        id: "fuzz-15142",
        source: "iNFO.VIEW.M.5EASURES()",
        kind: Expression,
        leading_equals: false,
        split: (11, 2, IdentifierToken, 7),
        baseline: Snapshot {
            tree: "0 3000 0 22 CONTAINS_RECOVERY DIAGNOSTICS
1 2204 0 11 DIAGNOSTICS
2 2200 0 4
3 250 0 4
2 6 4 1
2 2200 5 4
3 250 5 4
2 6 9 1
2 2200 10 1
3 250 10 1
1 301 22 0 DIAGNOSTICS
2 4000 11 11 RECOVERY CONTAINS_RECOVERY
3 201 11 2
3 250 13 7
3 1 20 1
3 2 21 1
",
            diagnostics: &[("DAXP1040", 3, 0, 11), ("DAXP1006", 3, 11, 11)],
        },
        control: Snapshot {
            tree: "0 3000 0 22
1 2004 0 22
2 2204 0 20
3 2200 0 4
4 250 0 4
3 6 4 1
3 2200 5 4
4 250 5 4
3 6 9 1
3 2200 10 1
4 250 10 1
3 6 11 1
3 2200 12 8
4 250 12 8
2 2300 20 2
3 1 20 1
3 2 21 1
1 301 22 0
",
            diagnostics: &[],
        },
    },
    Case {
        id: "fuzz-15698",
        source: "+INFO.VIEWTABLE1.5CALCULATE.5'O''B'Date ",
        kind: Expression,
        leading_equals: false,
        split: (16, 2, IdentifierToken, 9),
        baseline: Snapshot {
            tree: "0 3000 0 40 CONTAINS_RECOVERY DIAGNOSTICS
1 2001 0 16 DIAGNOSTICS
2 100 0 1
2 2204 1 15 DIAGNOSTICS
3 2200 1 4
4 250 1 4
3 6 5 1
3 2200 6 10
4 250 6 10
1 301 40 0 DIAGNOSTICS
2 4000 16 24 RECOVERY CONTAINS_RECOVERY
3 201 16 2
3 250 18 9
3 201 27 2
3 251 29 6
3 250 35 4
",
            diagnostics: &[("DAXP1040", 3, 1, 15), ("DAXP1006", 3, 16, 23)],
        },
        control: Snapshot {
            tree: "0 3000 0 40 CONTAINS_RECOVERY DIAGNOSTICS
1 2001 0 27 DIAGNOSTICS
2 100 0 1
2 2204 1 26 DIAGNOSTICS
3 2200 1 4
4 250 1 4
3 6 5 1
3 2200 6 10
4 250 6 10
3 6 16 1
3 2200 17 10
4 250 17 10
1 301 40 0 DIAGNOSTICS
2 4000 27 13 RECOVERY CONTAINS_RECOVERY
3 201 27 2
3 251 29 6
3 250 35 4
",
            diagnostics: &[("DAXP1040", 3, 1, 26), ("DAXP1006", 3, 27, 12)],
        },
    },
    Case {
        id: "fuzz-15824",
        source: "/* c */{SUM1.5CALCULATE%&&TABLE@pTOTAL/* open",
        kind: Expression,
        leading_equals: true,
        split: (12, 2, IdentifierToken, 9),
        baseline: Snapshot {
            tree: "0 3000 0 45 CONTAINS_RECOVERY DIAGNOSTICS
1 2500 0 12 CONTAINS_RECOVERY DIAGNOSTICS
2 3 7 1
2 2200 8 4
3 250 8 4
2 4 12 0 MISSING DIAGNOSTICS
1 301 45 0 DIAGNOSTICS
2 4000 12 33 RECOVERY CONTAINS_RECOVERY DIAGNOSTICS
3 201 12 2
3 250 14 9
3 300 23 1 DIAGNOSTICS
3 113 24 2
3 1010 26 5
3 7 31 1
3 250 32 6 DIAGNOSTICS
",
            diagnostics: &[
                ("DAXP1003", 3, 12, 0),
                ("DAXP1005", 3, 12, 26),
                ("DAXL1001", 3, 23, 1),
                ("DAXL1006", 3, 38, 7),
            ],
        },
        control: Snapshot {
            tree: "0 3000 0 45 CONTAINS_RECOVERY DIAGNOSTICS
1 2500 0 23 CONTAINS_RECOVERY DIAGNOSTICS
2 3 7 1
2 2204 8 15 DIAGNOSTICS
3 2200 8 4
4 250 8 4
3 6 12 1
3 2200 13 10
4 250 13 10
2 4 23 0 MISSING DIAGNOSTICS
1 301 45 0 DIAGNOSTICS
2 4000 23 22 RECOVERY CONTAINS_RECOVERY DIAGNOSTICS
3 300 23 1 DIAGNOSTICS
3 113 24 2
3 1010 26 5
3 7 31 1
3 250 32 6 DIAGNOSTICS
",
            diagnostics: &[
                ("DAXP1040", 3, 8, 15),
                ("DAXP1003", 3, 23, 0),
                ("DAXP1005", 3, 23, 15),
                ("DAXL1001", 3, 23, 1),
                ("DAXL1006", 3, 38, 7),
            ],
        },
    },
    Case {
        id: "fuzz-17120",
        source: "\tNOT1.5RETURN}RETURN==,",
        kind: Expression,
        leading_equals: true,
        split: (5, 2, ReturnKeyword, 6),
        baseline: Snapshot {
            tree: "0 3000 0 23 CONTAINS_RECOVERY DIAGNOSTICS
1 2200 0 5
2 250 1 4
1 301 23 0 DIAGNOSTICS
2 4000 5 18 RECOVERY CONTAINS_RECOVERY
3 201 5 2
3 1007 7 6
3 4 13 1
3 1007 14 6
3 107 20 2
3 5 22 1
",
            diagnostics: &[("DAXP1006", 3, 5, 18)],
        },
        control: Snapshot {
            tree: "0 3000 0 23 CONTAINS_RECOVERY DIAGNOSTICS
1 2204 0 13 DIAGNOSTICS
2 2200 0 5
3 250 1 4
2 6 5 1
2 2200 6 7
3 250 6 7
1 301 23 0 DIAGNOSTICS
2 4000 13 10 RECOVERY CONTAINS_RECOVERY
3 4 13 1
3 1007 14 6
3 107 20 2
3 5 22 1
",
            diagnostics: &[("DAXP1040", 3, 1, 12), ("DAXP1006", 3, 13, 10)],
        },
    },
    Case {
        id: "fuzz-17228",
        source: "(1.5&&Date1E5.5COLUMN",
        kind: Expression,
        leading_equals: true,
        split: (13, 2, ColumnKeyword, 6),
        baseline: Snapshot {
            tree: "0 3000 0 21 CONTAINS_RECOVERY DIAGNOSTICS
1 2000 0 13 CONTAINS_RECOVERY DIAGNOSTICS
2 1 0 1
2 2002 1 12
3 2005 1 3
4 201 1 3
3 113 4 2
3 2200 6 7
4 250 6 7
2 2 13 0 MISSING DIAGNOSTICS
1 301 21 0 DIAGNOSTICS
2 4000 13 8 RECOVERY CONTAINS_RECOVERY
3 201 13 2
3 1009 15 6
",
            diagnostics: &[("DAXP1002", 3, 13, 0), ("DAXP1005", 3, 13, 8)],
        },
        control: Snapshot {
            tree: "0 3000 0 21 CONTAINS_RECOVERY DIAGNOSTICS
1 2000 0 21 CONTAINS_RECOVERY DIAGNOSTICS
2 1 0 1
2 2002 1 20 DIAGNOSTICS
3 2005 1 3
4 201 1 3
3 113 4 2
3 2204 6 15 DIAGNOSTICS
4 2200 6 7
5 250 6 7
4 6 13 1
4 2200 14 7
5 250 14 7
2 2 21 0 MISSING DIAGNOSTICS
1 301 21 0
",
            diagnostics: &[("DAXP1040", 3, 6, 15), ("DAXP1002", 3, 21, 0)],
        },
    },
    Case {
        id: "fuzz-17737",
        source: "INFO.0xFFVIEW.MEASURES(",
        kind: Expression,
        leading_equals: false,
        split: (4, 2, IdentifierToken, 7),
        baseline: Snapshot {
            tree: "0 3000 0 23 CONTAINS_RECOVERY DIAGNOSTICS
1 2200 0 4
2 250 0 4
1 301 23 0 DIAGNOSTICS
2 4000 4 19 RECOVERY CONTAINS_RECOVERY
3 201 4 2
3 250 6 7
3 6 13 1
3 250 14 8
3 1 22 1
",
            diagnostics: &[("DAXP1006", 3, 4, 19)],
        },
        control: Snapshot {
            tree: "0 3000 0 23 CONTAINS_RECOVERY DIAGNOSTICS
1 2004 0 23 CONTAINS_RECOVERY DIAGNOSTICS
2 2204 0 22
3 2200 0 4
4 250 0 4
3 6 4 1
3 2200 5 8
4 250 5 8
3 6 13 1
3 2200 14 8
4 250 14 8
2 2300 22 1 CONTAINS_RECOVERY DIAGNOSTICS
3 1 22 1
3 2301 23 0 CONTAINS_RECOVERY DIAGNOSTICS
4 4001 23 0 RECOVERY CONTAINS_RECOVERY DIAGNOSTICS
3 2 23 0 MISSING DIAGNOSTICS
1 301 23 0
",
            diagnostics: &[("DAXP1001", 3, 23, 0), ("DAXP1002", 3, 23, 0)],
        },
    },
    Case {
        id: "fuzz-18673",
        source: "INFO*.VI.5EW.MEASURES()",
        kind: Expression,
        leading_equals: true,
        split: (8, 2, IdentifierToken, 2),
        baseline: Snapshot {
            tree: "0 3000 0 23 CONTAINS_RECOVERY DIAGNOSTICS
1 2002 0 8 CONTAINS_RECOVERY DIAGNOSTICS
2 2200 0 4
3 250 0 4
2 102 4 1
2 2204 5 3 CONTAINS_RECOVERY DIAGNOSTICS
3 2200 5 0 CONTAINS_RECOVERY DIAGNOSTICS
4 250 5 0 MISSING DIAGNOSTICS
3 6 5 1
3 2200 6 2
4 250 6 2
1 301 23 0 DIAGNOSTICS
2 4000 8 15 RECOVERY CONTAINS_RECOVERY
3 201 8 2
3 250 10 2
3 6 12 1
3 250 13 8
3 1 21 1
3 2 22 1
",
            diagnostics: &[
                ("DAXP1040", 3, 5, 3),
                ("DAXP1041", 3, 5, 0),
                ("DAXP1006", 3, 8, 15),
            ],
        },
        control: Snapshot {
            tree: "0 3000 0 23 CONTAINS_RECOVERY DIAGNOSTICS
1 2002 0 23 CONTAINS_RECOVERY DIAGNOSTICS
2 2200 0 4
3 250 0 4
2 102 4 1
2 2004 5 18 CONTAINS_RECOVERY DIAGNOSTICS
3 2204 5 16 CONTAINS_RECOVERY DIAGNOSTICS
4 2200 5 0 CONTAINS_RECOVERY DIAGNOSTICS
5 250 5 0 MISSING DIAGNOSTICS
4 6 5 1
4 2200 6 2
5 250 6 2
4 6 8 1
4 2200 9 3
5 250 9 3
4 6 12 1
4 2200 13 8
5 250 13 8
3 2300 21 2
4 1 21 1
4 2 22 1
1 301 23 0
",
            diagnostics: &[("DAXP1041", 3, 5, 0)],
        },
    },
    Case {
        id: "fuzz-19163",
        source: "TOTALNOTIN.50xFF/* c */.-\"open",
        kind: Expression,
        leading_equals: true,
        split: (10, 3, IdentifierToken, 3),
        baseline: Snapshot {
            tree: "0 3000 0 30 CONTAINS_RECOVERY DIAGNOSTICS
1 2200 0 10
2 250 0 10
1 301 30 0 DIAGNOSTICS
2 4000 10 20 RECOVERY CONTAINS_RECOVERY DIAGNOSTICS
3 201 10 3
3 250 13 3
3 6 23 1
3 101 24 1
3 204 25 5 DIAGNOSTICS
",
            diagnostics: &[("DAXP1006", 3, 10, 20), ("DAXL1002", 3, 25, 5)],
        },
        control: Snapshot {
            tree: "0 3000 0 30 CONTAINS_RECOVERY DIAGNOSTICS
1 2002 0 30 CONTAINS_RECOVERY DIAGNOSTICS
2 2204 0 24 CONTAINS_RECOVERY DIAGNOSTICS
3 2200 0 10
4 250 0 10
3 6 10 1
3 2200 11 12
4 250 11 5
3 6 23 1
3 2200 24 0 CONTAINS_RECOVERY DIAGNOSTICS
4 250 24 0 MISSING DIAGNOSTICS
2 101 24 1
2 2005 25 5 DIAGNOSTICS
3 204 25 5 DIAGNOSTICS
1 301 30 0
",
            diagnostics: &[
                ("DAXP1040", 3, 0, 24),
                ("DAXP1041", 3, 24, 0),
                ("DAXL1002", 3, 25, 5),
            ],
        },
    },
    Case {
        id: "fuzz-19288",
        source: "INFO.VIEW.MEASU1.5RES()",
        kind: Expression,
        leading_equals: true,
        split: (16, 2, IdentifierToken, 3),
        baseline: Snapshot {
            tree: "0 3000 0 23 CONTAINS_RECOVERY DIAGNOSTICS
1 2204 0 16 DIAGNOSTICS
2 2200 0 4
3 250 0 4
2 6 4 1
2 2200 5 4
3 250 5 4
2 6 9 1
2 2200 10 6
3 250 10 6
1 301 23 0 DIAGNOSTICS
2 4000 16 7 RECOVERY CONTAINS_RECOVERY
3 201 16 2
3 250 18 3
3 1 21 1
3 2 22 1
",
            diagnostics: &[("DAXP1040", 3, 0, 16), ("DAXP1006", 3, 16, 7)],
        },
        control: Snapshot {
            tree: "0 3000 0 23
1 2004 0 23
2 2204 0 21
3 2200 0 4
4 250 0 4
3 6 4 1
3 2200 5 4
4 250 5 4
3 6 9 1
3 2200 10 6
4 250 10 6
3 6 16 1
3 2200 17 4
4 250 17 4
2 2300 21 2
3 1 21 1
3 2 22 1
1 301 23 0
",
            diagnostics: &[],
        },
    },
    Case {
        id: "fuzz-19820",
        source: "/* c */\\dt\"2026-07-23\"<==>COLUMNDate1.5SUM",
        kind: UdfBody,
        leading_equals: false,
        split: (37, 2, IdentifierToken, 3),
        baseline: Snapshot {
            tree: "0 3001 0 42 CONTAINS_RECOVERY DIAGNOSTICS
1 2600 0 37 CONTAINS_RECOVERY DIAGNOSTICS
2 2601 0 0 CONTAINS_RECOVERY DIAGNOSTICS
3 1 0 0 MISSING DIAGNOSTICS
3 2602 0 0 CONTAINS_RECOVERY DIAGNOSTICS
4 250 0 0 MISSING DIAGNOSTICS
3 2 0 0 MISSING DIAGNOSTICS
2 115 24 2 DIAGNOSTICS
3 4000 0 24 RECOVERY CONTAINS_RECOVERY DIAGNOSTICS
4 300 7 1 DIAGNOSTICS
4 203 8 14
4 110 22 2
2 2200 26 11
3 250 26 11
1 301 42 0 DIAGNOSTICS
2 4000 37 5 RECOVERY CONTAINS_RECOVERY
3 201 37 2
3 250 39 3
",
            diagnostics: &[
                ("DAXP1068", 3, 7, 0),
                ("DAXP1061", 3, 7, 0),
                ("DAXP1005", 3, 7, 17),
                ("DAXL1001", 3, 7, 1),
                ("DAXP1002", 3, 24, 0),
                ("DAXP1006", 3, 37, 5),
            ],
        },
        control: Snapshot {
            tree: "0 3001 0 42 CONTAINS_RECOVERY DIAGNOSTICS
1 2600 0 42 CONTAINS_RECOVERY DIAGNOSTICS
2 2601 0 0 CONTAINS_RECOVERY DIAGNOSTICS
3 1 0 0 MISSING DIAGNOSTICS
3 2602 0 0 CONTAINS_RECOVERY DIAGNOSTICS
4 250 0 0 MISSING DIAGNOSTICS
3 2 0 0 MISSING DIAGNOSTICS
2 115 24 2 DIAGNOSTICS
3 4000 0 24 RECOVERY CONTAINS_RECOVERY DIAGNOSTICS
4 300 7 1 DIAGNOSTICS
4 203 8 14
4 110 22 2
2 2204 26 16 DIAGNOSTICS
3 2200 26 11
4 250 26 11
3 6 37 1
3 2200 38 4
4 250 38 4
1 301 42 0
",
            diagnostics: &[
                ("DAXP1068", 3, 7, 0),
                ("DAXP1061", 3, 7, 0),
                ("DAXP1005", 3, 7, 17),
                ("DAXL1001", 3, 7, 1),
                ("DAXP1002", 3, 24, 0),
                ("DAXP1040", 3, 26, 16),
            ],
        },
    },
];
