/* Операции службы echo — только для проверки ядра. Те же числа для Rust — в echo.rs. */
#pragma once
enum { ECHO_COPY = 1, ECHO_WHO, ECHO_SILENT, ECHO_COUNT, ECHO_RIGHT, ECHO_DISK,
       /* этими можно остановить саму службу, поэтому числа такие, на какие случайный вызов не попадёт */
       ECHO_CRASH = 1000, ECHO_SLOW, ECHO_POST, ECHO_HANG,
       ECHO_LAUNCH, ECHO_ADOPT };  /* запустить программу; после сбоя найти её снова */
