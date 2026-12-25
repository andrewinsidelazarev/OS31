// Общее для частей программы enemy.
#pragma once
#include "os.h"

bool alive();                                     // время жизни ещё не вышло
void rest();                                      // дождаться конца, ничего не делая
int attack_network(const char* what);             // network.cpp; возвращает, сколько удалось занять
int attack_tables(const char* what);              // tables.cpp
