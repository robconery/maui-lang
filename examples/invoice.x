module Invoice
  owns Invoice
    id      Id
    status  draft | sent | paid
    due     Time
    lines   List of Line up to 100
      description  Text
      quantity     Int
      price        Money
  uses Money
  port Invoices
    query find id
      returns Invoice or none
    command save invoice
  port Clock
    query now
      returns Time

query total for: invoice
  returns Money
  example empty invoice
    given count of invoice.lines == 0
    total for: invoice
    then result == 0
  does
    sum of line.price * line.quantity for each line in invoice.lines

query overdue invoice
  returns Bool
  reads Clock
  example drafts are never overdue
    given invoice.status == draft
    overdue invoice
    then result == false
  does
    invoice.status == sent and Clock.now > invoice.due

query late_fee for: invoice
  returns Money
  reads Clock
  ensures result >= 0
  example not overdue
    given invoice.status == draft
    late_fee for: invoice
    then result == 0
  does
    let owed = total for: invoice
    let late = overdue invoice
    when late and owed > 0
      Money.share of: owed, among: 20
    otherwise
      0

command add line, to: invoice
  writes Invoices
  requires invoice.status == draft
  requires line.quantity > 0
  requires line.price >= 0
  requires count of invoice.lines < 100
  ensures  count of invoice.lines == count of before.lines + 1
  example
    given count of invoice.lines == 0
    given line.quantity == 2
    given line.price == 500
    add line, to: invoice
    then total for: invoice == 1000
  example paid invoice
    given invoice.status == paid
    add line, to: invoice
    then rejected
  does
    Invoices.save invoice with lines: invoice.lines plus line

command send invoice
  writes Invoices
  requires invoice.status == draft
  requires count of invoice.lines > 0
  requires every line in invoice.lines has line.quantity > 0
  ensures  invoice.status == sent
  example
    given invoice.status == draft
    send invoice
    then invoice.status == sent
  example nothing to bill
    given count of invoice.lines == 0
    send invoice
    then rejected
  does
    Invoices.save invoice with status: sent

command pay invoice
  writes Invoices
  requires invoice.status == sent
  ensures  invoice.status == paid
  example
    given invoice.status == sent
    pay invoice
    then invoice.status == paid
  example still a draft
    given invoice.status == draft
    pay invoice
    then rejected
  does
    Invoices.save invoice with status: paid
