/* Начало модуля на ПК. Его main() переименована ключом компилятора. */
int module_main();
extern "C" __declspec(dllexport) int host_start() { return module_main(); }
