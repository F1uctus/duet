#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
extern void duet_main(void);
extern void duet_set_data_dir(const char *path);
extern void duet_input_result(const char *value);
extern void duet_microphone_result(bool allowed);
extern void duet_word_file_result(const uint8_t *data, size_t length, int32_t error);
