"""Generates the tiny test FARs in this directory with pynini.

The grammars use labels above 255 ("structural" symbols) named in a symbol
table that is stored inside the FAR on the FST itself, the way a
text-normalization grammar can carry its own vocabulary. Two archives:

* toy_classify.far, entry TOKENIZE_AND_CLASSIFY: bytes in, bytes plus
  structural labels out, symbol table on the output side. Accepts
  "I have 42 apples" with two analyses (a Quantity node around "42", or
  the digits left as words), weighted so the Quantity reading wins.
* toy_verbalize.far, entry ALL: structural labels plus bytes in, bytes out,
  symbol table on the input side. Reads "<Quantity> @integer 42 </>" and
  writes "forty two".

Requires pynini 2.1.x; run from any directory:

    python testdata/make_toy_far.py testdata/
"""

import sys

import pynini
from pynini.lib import pynutil

BASE = 0x1F0000
STRUCTURAL = {
  'OPEN(Quantity)': BASE + 0,
  'OPEN(Text)': BASE + 1,
  'CLOSE': BASE + 0x1000,
  'FIELD(integer)': BASE + 0x2000,
  'FIELD(words)': BASE + 0x2001,
  '#toy=1': 0x1FFFFF,
}


def symbol_table() -> pynini.SymbolTable:
  table = pynini.SymbolTable()
  table.add_symbol('<epsilon>', 0)
  for byte in range(1, 256):
    table.add_symbol(f'0x{byte:02x}', byte)
  for name, label in STRUCTURAL.items():
    table.add_symbol(name, label)
  return table


def label(name: str) -> pynini.Fst:
  """A one-arc acceptor carrying the structural label `name`."""
  fst = pynini.Fst()
  start = fst.add_state()
  end = fst.add_state()
  fst.set_start(start)
  fst.set_final(end)
  fst.add_arc(start, pynini.Arc(STRUCTURAL[name], STRUCTURAL[name], 0, end))
  return fst


def insert_label(name: str) -> pynini.Fst:
  return pynutil.insert(label(name))


def main(out_dir: str) -> None:
  table = symbol_table()
  digit = pynini.union(*[str(d) for d in range(10)])
  digits = pynini.closure(digit, 1)
  letter = pynini.union(
    *[chr(c) for c in range(ord('a'), ord('z') + 1)],
    *[chr(c) for c in range(ord('A'), ord('Z') + 1)],
  )
  word = pynini.closure(letter, 1)

  quantity = (
    insert_label('OPEN(Quantity)')
    + insert_label('FIELD(integer)')
    + digits
    + insert_label('CLOSE')
  )
  text_word = (
    insert_label('OPEN(Text)')
    + insert_label('FIELD(words)')
    + (word | digits)
    + insert_label('CLOSE')
  )
  token = pynutil.add_weight(quantity, 1.0) | pynutil.add_weight(text_word, 3.0)
  space = pynini.cross(' ', ' ')
  classify = token + pynini.closure(space + token)
  classify = classify.optimize()
  classify.set_output_symbols(table)
  with pynini.Far(
    f'{out_dir}/toy_classify.far', 'w', arc_type='standard', far_type='sttable'
  ) as far:
    far.add('TOKENIZE_AND_CLASSIFY', classify)

  number = pynini.string_map(
    [
      ('42', 'forty two'),
      ('7', 'seven'),
      ('100', 'one hundred'),
    ]
  )
  delete = pynutil.delete
  verbalize = (
    delete(label('OPEN(Quantity)'))
    + delete(label('FIELD(integer)'))
    + number
    + delete(label('CLOSE'))
  )
  verbalize = verbalize.optimize()
  verbalize.set_input_symbols(table)
  with pynini.Far(
    f'{out_dir}/toy_verbalize.far', 'w', arc_type='standard', far_type='sttable'
  ) as far:
    far.add('ALL', verbalize)


if __name__ == '__main__':
  main(sys.argv[1] if len(sys.argv) > 1 else '.')
