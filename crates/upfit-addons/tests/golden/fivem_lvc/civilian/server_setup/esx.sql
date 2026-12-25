-- Upfit: adds mycar to the ESX dealership. NOT YET TESTED ON A LIVE SERVER.
-- Run it once in the server's database, then: restart esx_vehicleshop
-- Running it again only updates this one car.
INSERT IGNORE INTO `vehicle_categories` (`name`, `label`) VALUES ('suvs', 'SUVs');
INSERT INTO `vehicles` (`name`, `model`, `price`, `category`)
VALUES ('Acme Cruiser', 'mycar', 45000, 'suvs')
ON DUPLICATE KEY UPDATE `name` = VALUES(`name`), `price` = VALUES(`price`), `category` = VALUES(`category`);
