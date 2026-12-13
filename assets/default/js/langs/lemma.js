/*! `lemma` grammar compiled for Highlight.js 11.11.1 */
(() => {
  var lemma = (() => {
    "use strict";
    return (hljs) => {
      const IDENT = /[a-zA-Z_][a-zA-Z0-9_]*/;

      // Primitive and generalized relations:
      // Covers: is, !is, in, !in, :->, :-<something>->, -<something>->, ->,
      // !=<something>, =<something>, !::, ::, :=, ==, !=, <=, >=, <~, !<~, <, >, +, -
      const RELATIONS = {
        scope: "lemma-relation",
        match: /\b(?:is|in)\b|!(?:is|in)\b|:-?[a-zA-Z0-9_]+->|:->|-[a-zA-Z0-9_]+->|->|!=[a-zA-Z0-9_]+|=[a-zA-Z0-9_]+|!::|::|:=|==|!=|<=|>=|!<~|<~|<|>|\+|-/
      };

      // Delimiters: (, ), [, ], {, }
      const DELIMITERS = {
        scope: "lemma-delimiter",
        match: /[()[\]{}]/
      };

      // Type attribution: `var: Type`
      // Negative lookahead ensures `:` is not part of `:->`, `:-<something>->`, `::`, or `:=`
      const TYPE_ATTRIBUTION = {
        match: [
          IDENT,
          /\s*/,
          /:(?!->|-[a-zA-Z0-9_]+->|:|=)/,
          /\s*/,
          IDENT
        ],
        scope: {
          1: "lemma-variable",
          3: "lemma-attribution",
          5: "lemma-type"
        }
      };

      // Parameter list inside function signatures or calls
      const PARAMS = {
        begin: /\(/,
        end: /\)/,
        beginScope: "lemma-delimiter",
        endScope: "lemma-delimiter",
        contains: [
          "self",
          TYPE_ATTRIBUTION,
          RELATIONS,
          DELIMITERS,
          {
            scope: "lemma-variable",
            match: IDENT
          }
        ]
      };

      // Function: `name(var: Type, var2: Type2) -> ReturnType`
      const FUNCTION_DEF = {
        begin: [
          IDENT,
          /(?=\s*\([^)]*\)\s*->)/
        ],
        beginScope: {
          1: "lemma-function"
        },
        end: /(?=[;\n]|$)/,
        contains: [
          PARAMS,
          {
            match: [
              /->/,
              /\s*/,
              IDENT
            ],
            scope: {
              1: "lemma-relation",
              3: "lemma-return-type"
            },
            endsParent: true
          }
        ]
      };

      // Partial function: `name(var: Type, var2: Type2) :-> ReturnType`
      const PARTIAL_FUNCTION_DEF = {
        begin: [
          IDENT,
          /(?=\s*\([^)]*\)\s*:->)/
        ],
        beginScope: {
          1: "lemma-partial-function"
        },
        end: /(?=[;\n]|$)/,
        contains: [
          PARAMS,
          {
            match: [
              /:->/,
              /\s*/,
              IDENT
            ],
            scope: {
              1: "lemma-relation",
              3: "lemma-return-type"
            },
            endsParent: true
          }
        ]
      };

      // Function calling: `name(var, var2)`
      const FUNCTION_CALL = {
        begin: [
          IDENT,
          /(?=\s*\()/
        ],
        beginScope: {
          1: "lemma-call"
        },
        end: /\)/,
        returnEnd: true,
        contains: [
          PARAMS
        ]
      };

      return {
        name: "Lemma",
        aliases: ["lemma"],
        contains: [
          hljs.HASH_COMMENT_MODE,
          FUNCTION_DEF,
          PARTIAL_FUNCTION_DEF,
          FUNCTION_CALL,
          TYPE_ATTRIBUTION,
          RELATIONS,
          DELIMITERS
        ]
      };
    };
  })();

  hljs.registerLanguage("lemma", lemma);
})();
