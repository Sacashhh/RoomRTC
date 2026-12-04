# Taller de Programacion BogoSoft

## Integrantes

- Ariel Salmaso :: 111139
- Camilo Ignacio Campos Durán :: 109368
- Franco Favotti :: 109388
- Lorenzo Greco :: 110118

## Como usar

A continuacion se detallan los pasos para compilar y ejecutar el programa.

### Compilacion

```Bash
cargo build
```

### Como correr

En terminales diferentes, ejecutar las siguientes lineas, de acuerdo a cual terminal quiere que corresponda:

> 1) Iniciar el servidor

```Bash
cargo run --bin servidor
```

> 2) Iniciar **un** cliente

```Bash
cargo run --bin cliente
```

[Nota:] Para poder visualizar mejor la aplicación en completo, será necesario iniciar 2 clientes como mínimo

> 3) Flujo

Ya iniciada la *app* tendremos apartados como "Registrar" o "Iniciar Sesión", selecionamos lo correspondiente y ya una vez *"logeados"* podremos realizar llamdaas entre los **usuarios registrados**

## Como testear

Ejecute el siguiente comando para ejecutar todos los test correspondientes:

```Bash
cargo test
```
