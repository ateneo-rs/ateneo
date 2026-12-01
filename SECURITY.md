# Seguridad

[English below](#security-policy)

## Cómo reportar una vulnerabilidad

**No abras un issue público** para una falla de seguridad: cualquiera podría verla antes de que esté corregida.

Repórtala en privado desde GitHub:

1. Entra en la pestaña **Security** de este repositorio.
2. Pulsa **Report a vulnerability**.
3. Completa el formulario. Solo lo ven las personas que mantienen Ateneo.

Por ahora este es el único canal. Más adelante habrá también un correo del proyecto, que se anotará aquí.

## Qué incluir en el reporte

- La versión de Ateneo (`ateneo --version` o `ateneo status`).
- El sistema donde lo encontraste (por ejemplo, Ubuntu 24.04, Windows 11 o Docker) y, si importa, la versión de PostgreSQL.
- Los pasos para reproducirlo.
- El impacto: qué puede hacer alguien que aproveche la falla y qué datos quedan expuestos.

## Plazos

- **Respuesta:** en 7 días como máximo, para confirmar que recibimos el reporte.
- **Evaluación:** en 14 días como máximo, para decirte si es una vulnerabilidad y qué tan grave es.
- **Corrección:** en 90 días como máximo, publicada en una versión nueva.

## Protección para quien investiga de buena fe

Si investigas y reportas de buena fe siguiendo esta política, el proyecto Ateneo:

- considera tu investigación autorizada en lo que depende del proyecto, y no iniciará ni apoyará acciones legales en tu contra por ella, ni por errores involuntarios cometidos de buena fe;
- si un tercero inicia acciones en tu contra y seguiste esta política, declarará que la seguiste.

Para que esto se aplique:

- Prueba solo en una instalación de Ateneo que sea tuya o que controles. Nunca en la de una institución o persona que no te haya dado permiso por escrito.
- No accedas, copies, cambies ni borres datos de otras personas más allá de lo mínimo para demostrar la falla. Si llegas a datos personales, detente y repórtalo.
- No interrumpas ni degrades ningún servicio.
- No publiques la falla hasta que esté corregida o hasta que pasen 90 días desde tu reporte, salvo que acordemos otra cosa.
- Cumple las leyes que te apliquen. Si tienes dudas, pregunta antes por el canal de reporte.

El proyecto solo puede responder por sí mismo. No puede autorizar pruebas en sistemas de terceros (las instituciones que usan Ateneo, GitHub u otros servicios) ni protegerte de acciones que ellos tomen. En muchos países, incluido Ecuador, entrar sin autorización a un sistema ajeno es un delito.

Esta sección se basa en los términos de disclose.io (CC0-1.0).

## Versiones con arreglos de seguridad

Mientras Ateneo esté en versiones 0.x, solo la **última versión publicada** recibe arreglos de seguridad. Si usas una versión anterior, actualiza a la última.

| Versión | Recibe arreglos |
|---|---|
| Última 0.x publicada | Sí |
| Versiones 0.x anteriores | No |

---

# Security policy

## How to report a vulnerability

**Do not open a public issue** for a security problem: anyone could see it before it is fixed.

Report it privately through GitHub:

1. Go to the **Security** tab of this repository.
2. Click **Report a vulnerability**.
3. Fill in the form. Only the Ateneo maintainers can see it.

For now this is the only channel. A project email address will be added here later.

## What to include in the report

- The Ateneo version (`ateneo --version` or `ateneo status`).
- The system where you found it (for example, Ubuntu 24.04, Windows 11 or Docker) and, if relevant, the PostgreSQL version.
- The steps to reproduce it.
- The impact: what someone exploiting it can do and which data is exposed.

## Timelines

- **Response:** within 7 days at most, to confirm that we received the report.
- **Assessment:** within 14 days at most, to tell you whether it is a vulnerability and how serious it is.
- **Fix:** within 90 days at most, released in a new version.

## Protection for good-faith research

If you research and report in good faith following this policy, the Ateneo project:

- considers your research authorized as far as the project is concerned, and will not start or support legal action against you for it, nor for unintentional mistakes made in good faith;
- if a third party starts action against you and you followed this policy, will state that you followed it.

For this to apply:

- Test only on an Ateneo installation that you own or control. Never on one belonging to an institution or person that has not given you written permission.
- Do not access, copy, change or delete other people's data beyond the minimum needed to demonstrate the problem. If you reach personal data, stop and report it.
- Do not interrupt or degrade any service.
- Do not publish the problem until it is fixed or until 90 days have passed since your report, unless we agree otherwise.
- Follow the laws that apply to you. If in doubt, ask first through the reporting channel.

The project can only answer for itself. It cannot authorize testing on third-party systems (the institutions that use Ateneo, GitHub or other services) or protect you from actions they take. In many countries, including Ecuador, accessing someone else's system without authorization is a crime.

This section is based on the disclose.io terms (CC0-1.0).

## Versions that receive security fixes

While Ateneo is on 0.x versions, only the **latest released version** receives security fixes. If you use an older version, upgrade to the latest one.

| Version | Receives fixes |
|---|---|
| Latest released 0.x | Yes |
| Older 0.x versions | No |
