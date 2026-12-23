// Programs of the tests. `make.sh` builds them.
extern volatile int total;

__attribute__((always_inline)) static inline void price(int item) {
  total = total / item;
}

__attribute__((noinline)) void cart(int item) {
  total = total + 1;
  price(item);
  total = total + 2;
}

volatile int total;

void shop(void) {
  cart(3);
  total = total + 4;
}
