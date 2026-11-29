# VS Code Rootpin link smoke test

From the checkout, register the project root and capture page 1 of the [PDF fixture](tests/fixtures/annotation-v1.pdf).

```sh
rpin root add rpin-project "$PWD"
rpin capture "$PWD/tests/fixtures/annotation-v1.pdf" --alias rpin-annotation-fixture --page 1 --markdown
```

Open this file in VS Code’s Text Editor. Ctrl-click the `rpin:` URI below to open page 1 in your PDF viewer.

[annotation-v1.pdf](rpin:rpin-annotation-fixture#page=1)
