/* Included ahead of every objc4 C++ file (anuvad/objc/build.sh).
 *
 * objc4 uses parts of the C++ library without including their headers,
 * because the libc++ Apple builds it with brought them in through others.
 * libc++ 23 has stopped doing that, so they're included here:
 *   <type_traits>  std::is_destructible and friends, in llvm-type_traits.h
 *   <exception>    std::terminate, in objc-exception.mm
 *   <variant>      std::variant, in objc-class.mm
 *
 * libobjc links libc++abi but not libc++, so libc++'s own checks can't call
 * std::__libcpp_verbose_abort, which is in libc++. They trap instead, as
 * libc++ does where its library lacks that function.
 */
#define _LIBCPP_VERBOSE_ABORT(...) __builtin_abort()
#include <type_traits>
#include <exception>
#include <variant>
