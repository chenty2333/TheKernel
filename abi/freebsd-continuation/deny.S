/* Fail closed before the variadic generic Linux syscall trampoline. */
#include <sys/syscall.h>
.text
.globl __wrap_syscall
.type __wrap_syscall,@function
__wrap_syscall:
    cmp $SYS_inotify_init, %edi
    je .Ldeny_input
    cmp $SYS_inotify_init1, %edi
    je .Ldeny_input
    cmp $SYS_inotify_add_watch, %edi
    je .Ldeny_input
    cmp $SYS_inotify_rm_watch, %edi
    je .Ldeny_input
    jmp __real_syscall
.Ldeny_input:
    ud2
.size __wrap_syscall, .-__wrap_syscall
.section .note.GNU-stack,"",@progbits
