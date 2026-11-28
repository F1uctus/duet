#include <stdbool.h>
extern void duet_main(void);
extern void duet_set_data_dir(const char *path);
extern void duet_input_result(const char *value);
extern void duet_microphone_result(bool allowed);
