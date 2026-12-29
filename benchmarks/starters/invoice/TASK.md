Add fn invoice(cents: Int, quantity: Int, discount: Int) -> Int to main.och.
Preserve subtotal. Discount is an integer percentage from 0 through 100.
Subtract the discount (rounded down to whole cents) from the subtotal.
Then add 5% tax on the discounted amount, rounded to nearest cent with
half cents rounded up. Inputs are nonnegative and all intermediates fit Int.
Keep this a library without a main function or top-level output.
