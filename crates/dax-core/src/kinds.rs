/// Lexical IDs. These are not the token IDs in the CST.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TokenKind {
    None = 0,
    BadToken = 1,
    EndOfFileToken = 2,
    IdentifierToken = 3,
    QuotedIdentifierToken = 4,
    BracketedIdentifierToken = 5,
    IntegerLiteralToken = 6,
    DecimalLiteralToken = 7,
    ScientificLiteralToken = 8,
    DateLiteralToken = 9,
    StringLiteralToken = 10,
    DefineKeyword = 11,
    EvaluateKeyword = 12,
    OrderKeyword = 13,
    ByKeyword = 14,
    StartKeyword = 15,
    AtKeyword = 16,
    VarKeyword = 17,
    ReturnKeyword = 18,
    MeasureKeyword = 19,
    ColumnKeyword = 20,
    TableKeyword = 21,
    FunctionKeyword = 22,
    WithKeyword = 23,
    VisualKeyword = 24,
    ShapeKeyword = 25,
    AxisKeyword = 26,
    GroupKeyword = 27,
    TotalKeyword = 28,
    DensifyKeyword = 29,
    InKeyword = 30,
    NotKeyword = 31,
    OpenParenToken = 32,
    CloseParenToken = 33,
    OpenBraceToken = 34,
    CloseBraceToken = 35,
    CommaToken = 36,
    DotToken = 37,
    AtToken = 38,
    ColonToken = 39,
    PlusToken = 40,
    MinusToken = 41,
    StarToken = 42,
    SlashToken = 43,
    CaretToken = 44,
    AmpersandToken = 45,
    EqualsToken = 46,
    StrictEqualsToken = 47,
    NotEqualsToken = 48,
    LessThanToken = 49,
    LessThanOrEqualsToken = 50,
    GreaterThanToken = 51,
    GreaterThanOrEqualsToken = 52,
    AndAndToken = 53,
    OrOrToken = 54,
    LambdaArrowToken = 55,
}

impl TokenKind {
    pub const fn syntax_id(self) -> u16 {
        let id = self as u16;
        match id {
            0 => 0,
            1..=2 => 300 + (id - 1),
            3..=5 => 250 + (id - 3),
            6..=10 => 200 + (id - 6),
            11..=31 => 1000 + (id - 11),
            32..=39 => 1 + (id - 32),
            _ => 100 + (id - 40),
        }
    }
}

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TriviaKind {
    None = 0,
    WhitespaceTrivia = 1,
    EndOfLineTrivia = 2,
    ByteOrderMarkTrivia = 3,
    SlashSlashCommentTrivia = 4,
    DashDashCommentTrivia = 5,
    DocumentationCommentTrivia = 6,
    DelimitedCommentTrivia = 7,
    SkippedTokensTrivia = 8,
}

impl TriviaKind {
    pub const fn syntax_id(self) -> u16 {
        match self {
            Self::None => 0,
            _ => 1199 + self as u16,
        }
    }
}

#[repr(u16)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NodeKind {
    ParenthesizedExpression = 2000,
    PrefixUnaryExpression = 2001,
    BinaryExpression = 2002,
    MembershipExpression = 2003,
    CallExpression = 2004,
    LiteralExpression = 2005,
    IdentifierName = 2200,
    QuotedName = 2201,
    BracketedName = 2202,
    QualifiedName = 2203,
    DottedName = 2204,
    ArgumentList = 2300,
    Argument = 2301,
    OmittedArgument = 2302,
    VariableExpression = 2400,
    VariableDeclaration = 2401,
    ReturnClause = 2402,
    TableConstructorExpression = 2500,
    RowConstructorExpression = 2501,
    LambdaExpression = 2600,
    ParameterList = 2601,
    Parameter = 2602,
    ParameterTypeClause = 2603,
    TypeHint = 2604,
    SubtypeHint = 2605,
    PassingModeHint = 2606,
    DefaultValueClause = 2607,
    ExpressionCompilationUnit = 3000,
    UdfBodyCompilationUnit = 3001,
    QueryCompilationUnit = 3002,
    VisualCalculationCompilationUnit = 3003,
    FormulaDefinitionCompilationUnit = 3004,
    EvaluateStatement = 3100,
    OrderByClause = 3101,
    OrderByItem = 3102,
    StartAtClause = 3103,
    DefineSection = 3104,
    MeasureDefinition = 3200,
    ColumnDefinition = 3201,
    TableDefinition = 3202,
    QueryVariableDefinition = 3203,
    FunctionDefinition = 3204,
    MParameterDefinition = 3205,
    EntityDefinition = 3206,
    DefinitionAnnotation = 3207,
    VisualShapeClause = 3300,
    VisualAxisClause = 3301,
    VisualGroupClause = 3302,
    VisualTotalClause = 3303,
    VisualDensifyClause = 3304,
    SkippedTokens = 4000,
    MissingExpression = 4001,
    UnknownStatement = 4002,
}

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SourceKind {
    Expression = 0,
    Measure = 1,
    CalculatedColumn = 2,
    CalculatedTable = 3,
    CalculationItem = 4,
    FormatStringExpression = 5,
    RowLevelSecurity = 6,
    DetailRows = 7,
    DataCoverage = 8,
    UdfBody = 9,
    Query = 10,
    VisualCalculation = 11,
    FormulaDefinition = 12,
}

impl SourceKind {
    pub const fn root(self) -> NodeKind {
        match self {
            Self::UdfBody => NodeKind::UdfBodyCompilationUnit,
            Self::Query => NodeKind::QueryCompilationUnit,
            Self::VisualCalculation => NodeKind::VisualCalculationCompilationUnit,
            Self::FormulaDefinition => NodeKind::FormulaDefinitionCompilationUnit,
            _ => NodeKind::ExpressionCompilationUnit,
        }
    }
}

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Severity {
    Hidden = 0,
    Info = 1,
    Warning = 2,
    Error = 3,
}

macro_rules! diagnostics {
    ($($name:ident => $code:literal),+ $(,)?) => {
        /// Only `as_str()` is a wire ID; the byte discriminant is arena-local.
        #[repr(u8)]
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum DiagCode { $($name),+ }

        impl DiagCode {
            pub const fn as_str(self) -> &'static str {
                match self { $(Self::$name => $code),+ }
            }
        }
    };
}

diagnostics! {
    UnrecognizedCharacter => "DAXL1001",
    UnterminatedString => "DAXL1002",
    UnterminatedQuotedIdentifier => "DAXL1003",
    UnterminatedBracketedIdentifier => "DAXL1004",
    UnterminatedDateLiteral => "DAXL1005",
    UnterminatedDelimitedComment => "DAXL1006",
    CandidateLengthExceeded => "DAXL1007",
    ElementCountExceeded => "DAXL1008",
    ExpressionExpected => "DAXP1001",
    CloseParenExpected => "DAXP1002",
    CloseBraceExpected => "DAXP1003",
    CommaExpected => "DAXP1004",
    UnexpectedTokensSkipped => "DAXP1005",
    UnexpectedContentAfterExpression => "DAXP1006",
    MaximumNestingDepthExceeded => "DAXP1007",
    IdentifierExpected => "DAXP1008",
    LeadingEqualsNotPermitted => "DAXP1020",
    DottedNameNotCallable => "DAXP1040",
    EmptyDottedSegment => "DAXP1041",
    DottedNameCannotQualify => "DAXP1042",
    KeywordNotPermittedAsName => "DAXP1043",
    NotCallable => "DAXP1045",
    LambdaArrowExpected => "DAXP1060",
    ParameterNameExpected => "DAXP1061",
    ParameterHintExpected => "DAXP1062",
    UnrecognizedParameterHint => "DAXP1063",
    TooManyParameterHints => "DAXP1064",
    ParameterHintsOutOfOrder => "DAXP1065",
    DuplicateParameterHint => "DAXP1066",
    LambdaOnlyAtUdfRoot => "DAXP1067",
    ParameterListOpenParenExpected => "DAXP1068",
    KeywordNotPermittedAsParameterName => "DAXP1069",
    ReturnExpected => "DAXP1080",
    VariableNameExpected => "DAXP1081",
    VariableEqualsExpected => "DAXP1082",
    VariableNameCannotBeDelimited => "DAXP1083",
    KeywordNotPermittedAsVariableName => "DAXP1084",
    EvaluateStatementExpected => "DAXP1200",
    DefinitionNameExpected => "DAXP1201",
    DefinitionEqualsExpected => "DAXP1202",
    ByExpected => "DAXP1203",
    AtExpected => "DAXP1204",
    UnknownQueryStatement => "DAXP1205",
    VisualShapeKeywordExpected => "DAXP1206",
}

impl DiagCode {
    pub const fn severity(self) -> Severity {
        match self {
            Self::UnrecognizedParameterHint => Severity::Warning,
            _ => Severity::Error,
        }
    }
}
