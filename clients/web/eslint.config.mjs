import eslint from '@eslint/js';
import stylistic from '@stylistic/eslint-plugin';
import importX from 'eslint-plugin-import-x';
import kerfjs from 'eslint-plugin-kerfjs';
import simpleImportSort from 'eslint-plugin-simple-import-sort';
import tsdoc from 'eslint-plugin-tsdoc';
import globals from 'globals';
import tseslint from 'typescript-eslint';

export default tseslint.config(
  {
    ignores: [
      'dist/**',
      'dist-host/**',
      'dist-saver/**',
      'target/**',
      'src-tauri/**',
      'node_modules/**',
      'test-results/**',
      'playwright-report/**',
    ],
  },
  {
    linterOptions: {
      reportUnusedDisableDirectives: 'error',
    },
  },
  eslint.configs.recommended,
  ...tseslint.configs.strictTypeChecked,
  {
    languageOptions: {
      parserOptions: {
        projectService: true,
        tsconfigRootDir: import.meta.dirname,
      },
    },
    plugins: {
      '@stylistic': stylistic,
      'simple-import-sort': simpleImportSort,
      import: importX,
      tsdoc,
    },
    rules: {
      '@typescript-eslint/consistent-type-imports': 'error',
      '@typescript-eslint/restrict-template-expressions': [
        'error',
        {
          allowNumber: true,
          allowBoolean: true,
          allow: [
            { from: 'file', name: 'SafeHtml' },
            { from: 'lib', name: 'URLSearchParams' },
          ],
        },
      ],
      '@typescript-eslint/strict-boolean-expressions': 'error',
      '@typescript-eslint/switch-exhaustiveness-check': 'error',
      'simple-import-sort/imports': 'error',
      'simple-import-sort/exports': 'error',
      'import/first': 'error',
      'import/newline-after-import': 'error',
      'import/no-duplicates': 'error',
      'tsdoc/syntax': 'warn',
      // Childless JSX elements, native and custom, use the self-closing form (HS2-G5WBZ5).
      '@stylistic/jsx-self-closing-comp': ['error', { component: true, html: true }],
      // Prettier owns layout: no `prettier-ignore` escapes, and no minified code lines that
      // only an ignore could keep (HS2-PR1BST). Scope a lint exception with a block
      // `eslint-disable`/`eslint-enable` pair and a `--` reason instead.
      'no-warning-comments': ['error', { terms: ['prettier-ignore'], location: 'start' }],
      '@stylistic/max-len': [
        'error',
        {
          code: 200,
          ignoreComments: true,
          ignoreStrings: true,
          ignoreTemplateLiterals: true,
          ignoreRegExpLiterals: true,
          ignoreUrls: true,
        },
      ],
    },
  },
  kerfjs.configs.recommended,
  {
    // High-volume legacy patterns require broader migrations. Every other strict
    // typed and Kerf correctness rule remains enforced, including in new files.
    rules: {
      '@typescript-eslint/no-non-null-assertion': 'off',
      '@typescript-eslint/strict-boolean-expressions': 'off',
    },
  },
  {
    // HS2-BMENC8: the ESLint CLI budgets existing assertions by production file.
    files: ['src/**/*.{ts,tsx,mts,cts}'],
    ignores: ['src/**/*.{test,spec,d}.{ts,tsx,mts,cts}'],
    rules: { '@typescript-eslint/no-non-null-assertion': 'error' },
  },
  {
    // Typed request/response boundaries are intentionally narrowed by their callers.
    files: ['src/api.ts'],
    rules: {
      '@typescript-eslint/no-invalid-void-type': 'off',
      '@typescript-eslint/no-misused-spread': 'off',
      '@typescript-eslint/no-unsafe-argument': 'off',
      '@typescript-eslint/no-unsafe-member-access': 'off',
      '@typescript-eslint/no-unsafe-return': 'off',
      'import/first': 'off',
    },
  },
  {
    // Every child process in src/ goes through src/child-process.ts, which strips inherited
    // repository-locating GIT_* variables so a git hook or `git bisect run` cannot redirect a spawned
    // git or Hot Sheet binary into the calling repository (HS2-T1H6NP).
    files: ['src/**/*.{ts,tsx,mts}'],
    ignores: ['src/child-process.ts'],
    rules: {
      '@typescript-eslint/no-restricted-imports': [
        'error',
        {
          paths: ['node:child_process', 'child_process'].map((name) => ({
            name,
            allowTypeImports: true,
            message: 'Spawn through src/child-process.ts so inherited GIT_DIR and friends are stripped (HS2-T1H6NP).',
          })),
        },
      ],
    },
  },
  {
    // HS2-2J1VE6: one conversion from a caught value to display text. Use `errorText()` from
    // src/json-value.ts instead of re-spelling `reason instanceof Error ? reason.message : String(reason)`.
    files: ['src/**/*.{ts,tsx,mts}', 'tests/**/*.{ts,tsx,mts}'],
    ignores: ['src/json-value.ts'],
    rules: {
      'no-restricted-syntax': [
        'error',
        {
          selector:
            "ConditionalExpression[test.type='BinaryExpression'][test.operator='instanceof'][test.right.name='Error'][consequent.property.name='message'][alternate.callee.name='String']",
          message: "Use errorText() from src/json-value.ts for a caught value's display text (HS2-2J1VE6).",
        },
      ],
    },
  },
  {
    // HS2-ECT6FE: web APIs that do nothing in the Tauri desktop webview. Wry 0.57's WKWebView UI
    // delegate implements no JavaScript alert, confirm, or prompt panel, and wry creates no new
    // window unless the shell handles it; the desktop shell now routes new windows (HS2-0A7FWS). Use in-app dialogs.
    files: ['src/**/*.{ts,tsx,mts}'],
    ignores: ['src/**/*.test.ts'],
    rules: {
      'no-alert': 'error',
      'no-restricted-globals': [
        'error',
        ...['alert', 'confirm', 'prompt'].map((name) => ({
          name,
          message: `${name}() shows nothing in the desktop webview; use an in-app dialog (HS2-ECT6FE).`,
        })),
        {
          name: 'open',
          message:
            'Open windows through openExternal() in src/open-external.ts; the desktop shell routes it (HS2-0A7FWS).',
        },
      ],
      'no-restricted-properties': [
        'error',
        ...['window', 'globalThis', 'self'].flatMap((object) => [
          ...['alert', 'confirm', 'prompt'].map((property) => ({
            object,
            property,
            message: `${property}() shows nothing in the desktop webview; use an in-app dialog (HS2-ECT6FE).`,
          })),
          {
            object,
            property: 'open',
            message:
              'Open windows through openExternal() in src/open-external.ts; the desktop shell routes it (HS2-0A7FWS).',
          },
        ]),
      ],
    },
  },
  {
    // HS2-K5E2KF: consumers use the public trailing-task contract, never timer internals.
    files: ['**/*.{ts,tsx,mts,mjs}'],
    ignores: ['src/trailing-task.ts'],
    rules: {
      'no-restricted-imports': [
        'error',
        {
          patterns: [
            {
              group: ['**/trailing-task-internal', '**/trailing-task-internal.ts'],
              message: 'Import the public trailing-task module instead (HS2-K5E2KF).',
            },
          ],
        },
      ],
    },
  },
  {
    files: ['src/dev-server.ts'],
    rules: { '@typescript-eslint/no-unsafe-return': 'off' },
  },
  {
    files: ['src/ux-demo/main.tsx'],
    rules: {
      '@stylistic/array-bracket-spacing': ['error', 'never'],
      '@stylistic/arrow-spacing': 'error',
      '@stylistic/block-spacing': 'error',
      '@stylistic/comma-spacing': ['error', { before: false, after: true }],
      '@stylistic/computed-property-spacing': ['error', 'never'],
      '@stylistic/function-call-spacing': ['error', 'never'],
      '@stylistic/indent': [
        'error',
        2,
        {
          SwitchCase: 1,
          ignoredNodes: ['ConditionalExpression', 'ConditionalExpression *', 'TSUnionType', 'TSUnionType *'],
        },
      ],
      '@stylistic/key-spacing': 'error',
      '@stylistic/keyword-spacing': 'error',
      '@stylistic/max-statements-per-line': ['error', { max: 1 }],
      '@stylistic/object-curly-spacing': ['error', 'always'],
      '@stylistic/semi-spacing': 'error',
      '@stylistic/space-before-blocks': 'error',
      '@stylistic/space-in-parens': ['error', 'never'],
      '@stylistic/space-infix-ops': 'error',
      '@stylistic/template-curly-spacing': ['error', 'never'],
    },
  },
  {
    files: ['**/*.test.ts', '**/*.spec.ts', 'tests/**/*.ts'],
    rules: {
      '@typescript-eslint/consistent-type-imports': 'off',
      '@typescript-eslint/no-unsafe-argument': 'off',
      '@typescript-eslint/no-unsafe-assignment': 'off',
      '@typescript-eslint/no-unsafe-call': 'off',
      '@typescript-eslint/no-unsafe-member-access': 'off',
      '@typescript-eslint/no-unsafe-return': 'off',
      '@typescript-eslint/no-deprecated': 'off',
      '@typescript-eslint/require-await': 'off',
    },
  },
  {
    // HS2-HK6KMT: Node scripts and this config are linted without a TypeScript project.
    files: ['scripts/**/*.{mjs,mts}', 'eslint.config.mjs'],
    ...tseslint.configs.disableTypeChecked,
    languageOptions: {
      ...tseslint.configs.disableTypeChecked.languageOptions,
      globals: globals.node,
    },
    rules: {
      ...tseslint.configs.disableTypeChecked.rules,
      'tsdoc/syntax': 'off', // HS2-HK6KMT: untyped Node scripts use JSDoc type annotations, not TSDoc.
    },
  },
  {
    // Browser callbacks in these Node-driven fixtures execute inside Playwright (HS2-HK6KMT).
    files: [
      'scripts/change-stream-worker-profile.mjs',
      'scripts/desktop-storage-smoke.mjs',
      'scripts/local-host.e2e.test.mjs',
      'scripts/stable-dev.e2e.test.mjs',
    ],
    languageOptions: { globals: globals.browser },
  },
);
