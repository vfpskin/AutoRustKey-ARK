# Resaltado de sintaxis ARK para VS Code

Colorea `.ark`, `.arkui` y `.arkskin`. No necesita Node ni compilar nada.

Instalación: copiar esta carpeta `vscode-ark` a
`%USERPROFILE%\.vscode\extensions\autorustkey` y reiniciar VS Code.

```powershell
Copy-Item -Recurse -Force tools\editor\vscode-ark "$env:USERPROFILE\.vscode\extensions\autorustkey"
```

`.arkskin` usa la gramática CSS que trae VS Code, más los comentarios `;` y `//`.
