# Out-of-tree build against the running kernel's build tree.
# On the deck:  make            (KDIR defaults to /lib/modules/$(uname -r)/build)
# Elsewhere:    make KDIR=/path/to/kernel-tree

obj-m += mt7927_rawbar.o

KDIR ?= /lib/modules/$(shell uname -r)/build

all:
	$(MAKE) -C $(KDIR) M=$(CURDIR) modules

clean:
	$(MAKE) -C $(KDIR) M=$(CURDIR) clean